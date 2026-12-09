//! `govinfo_search`: the Government Publishing Office's documents, by keyword and optionally by
//! collection, most recently published first.

use refinery_base::tool_impl;
use std::{future::Future, pin::Pin};

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use super::contract::field;
use super::{Endpoints, data_gov, http, json_of, key_trouble, limit_of, post};
use refinery_base::dotenv::Keys;
use refinery_base::keys::keys;
use refinery_memory::now;

#[derive(Debug, Clone, Deserialize)]
pub struct GovinfoSearchArgs {
	/// The search as GovInfo takes it: words, a phrase in quotes, or its own field filters.
	pub query: String,
	/// A collection's code, narrowing the search to it: PLAW, BILLS, FR, CRS, CHRG, AUTH.
	pub collection: Option<String>,
	/// How many documents, most recently published first: 1 to 50, 10 by default.
	pub limit: Option<usize>,
}

/// One request as GovInfo takes it: the address and the body are the future's own. `Send`,
/// so that a test can stand in for the source.
type Sending = Pin<Box<dyn Future<Output = Result<http::Answer, ToolExecutionError>> + Send>>;

/// The body of a search: a page of results from the first, newest published first.
fn govinfo_body(query: &str, page_size: usize) -> Value {
	json!({
		"query": query,
		"pageSize": page_size,
		"offsetMark": "*",
		"sorts": [{"field": "publishdate", "sortOrder": "DESC"}],
	})
}

/// What came back, or the error of the last ask. A sort GovInfo does not take is asked again
/// without one: the source does not say why a request fails.
async fn asked(
	send: &impl Fn(String, Value) -> Sending,
	url: &str,
	query: &str,
	page_size: usize,
) -> Result<http::Answer, ToolExecutionError> {
	let sorted = govinfo_body(query, page_size);
	let Ok(answer) = send(url.to_string(), sorted).await else {
		// A connection that dropped is one more try, without the sort.
		return send(url.to_string(), plain_body(query, page_size)).await;
	};
	if answer.status >= 500 {
		return send(url.to_string(), plain_body(query, page_size)).await;
	}
	Ok(answer)
}

/// The same search, in whatever order the source gives.
fn plain_body(query: &str, page_size: usize) -> Value {
	json!({
		"query": query,
		"pageSize": page_size,
		"offsetMark": "*",
	})
}

pub async fn govinfo_search_in(
	args: &GovinfoSearchArgs,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let (key, _) = data_gov(keys);
	let url = format!("{}?api_key={key}", endpoints.govinfo);
	let send = |url: String, body: Value| -> Sending {
		Box::pin(async move { post(&url, &body).await })
	};
	govinfo_search_with(args, &url, keys, &send).await
}

async fn govinfo_search_with(
	args: &GovinfoSearchArgs,
	url: &str,
	keys: &Keys,
	send: &impl Fn(String, Value) -> Sending,
) -> Result<String, ToolExecutionError> {
	let query = args.query.trim();
	if query.is_empty() {
		return Err(ToolExecutionError::other("query is empty"));
	}
	let limit = limit_of(args.limit)?;
	let collection = args
		.collection
		.as_deref()
		.map(str::trim)
		.unwrap_or_default()
		.to_uppercase();
	if !collection.is_empty()
		&& (!(2..=8).contains(&collection.chars().count())
			|| !collection
				.chars()
				.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
	{
		return Err(ToolExecutionError::other(format!(
			"collection is a code as GovInfo writes it, such as PLAW or FR, not {:?}",
			args.collection.as_deref().unwrap_or_default()
		)));
	}
	let (_, how) = data_gov(keys);
	let narrowed = if collection.is_empty() {
		query.to_string()
	} else {
		format!("collection:{collection} {query}")
	};
	let answer = asked(send, url, &narrowed, limit).await?;
	if !answer.ok() {
		// A source that refuses sometimes says the key back.
		let said = refinery_base::keys::redacted(&String::from_utf8_lossy(&answer.body));
		let own = keys.get("api_data_gov").is_some();
		if let Some(trouble) = key_trouble("GovInfo", how, own, answer.status, &said) {
			return Err(ToolExecutionError::other(trouble));
		}
		return Err(http::refused(&answer));
	}
	let mut found = json_of(&answer)?;
	// A collection that narrows the search to nothing: asked again over every collection,
	// because a code GovInfo does not know narrows to nothing too.
	let mut widened = false;
	if !collection.is_empty() && found["count"].as_u64().unwrap_or(0) == 0 {
		let every = asked(send, url, query, limit).await?;
		if every.ok()
			&& let Ok(all) = json_of(&every)
		{
			found = all;
			widened = true;
		}
	}
	let results = found["results"].as_array().cloned().unwrap_or_default();
	let count = found["count"].as_u64().unwrap_or(0);
	let counted = if widened {
		format!(
			"nothing in collection {collection} holds the search; GovInfo counts {count} in all collections"
		)
	} else {
		format!("GovInfo counts {count}")
	};

	let mut out = format!(
		"govinfo_search: {:?}{} · GovInfo · asked {} · with {how} · {counted} · {} shown, most recently published first\n",
		args.query,
		if collection.is_empty() || widened {
			String::new()
		} else {
			format!(" in collection {collection}")
		},
		now(),
		results.len(),
	);
	for (at, item) in results.iter().take(limit).enumerate() {
		let authors = item["governmentAuthor"]
			.as_array()
			.map(|authors| {
				authors
					.iter()
					.filter_map(Value::as_str)
					.collect::<Vec<_>>()
					.join("; ")
			})
			.unwrap_or_default();
		let package = field(item, "packageId");
		out.push_str(&format!(
			"{}. {} · {} · {} · {}{}\n   https://www.govinfo.gov/content/pkg/{package}/pdf/{package}.pdf\n",
			at + 1,
			package,
			field(item, "dateIssued"),
			field(item, "collectionCode"),
			field(item, "title"),
			if authors.is_empty() {
				String::new()
			} else {
				format!(" · {authors}")
			},
		));
	}
	if results.is_empty() {
		out.push_str("nothing in GovInfo's index holds the search\n");
	}
	out.push_str("a document is at the address above when GovInfo published it as a PDF; a collection's documents are at https://www.govinfo.gov/app/collection/{code}\n");
	Ok(out)
}

pub struct GovinfoSearch;

tool_impl! {
	GovinfoSearch {
		name: "govinfo_search",
		args: GovinfoSearchArgs,
		description: "The Government Publishing Office's documents: public laws, bills, the Federal Register, CRS reports, hearings and more, by keyword and optionally by collection, most recently published first. Limited under the demo key; set api_data_gov in [keys].",
		parameters: json!({"type":"object","required":["query"],"properties":{
					"query":{"type":"string","description":"Words, a phrase in quotes, or a filter as GovInfo takes it, such as publishdate:range(2026-01-01,2026-12-31)"},
					"collection":{"type":"string","description":"A collection's code: PLAW, BILLS, FR, CRS, CHRG, AUTH; all collections when omitted"},
					"limit":{"type":"integer","description":"How many documents: 1 to 50, 10 by default"}
				}}),
		call: args => govinfo_search_in(&args, &Endpoints::live(), &keys()).await,
	}
}

#[cfg(test)]
mod tests;
