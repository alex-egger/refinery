//! `govinfo_search`: the Government Publishing Office's documents, by keyword and optionally by
//! collection, most recently published first.

use std::{future::Future, pin::Pin};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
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

impl Tool for GovinfoSearch {
	const NAME: &'static str = "govinfo_search";
	type Error = ToolExecutionError;
	type Args = GovinfoSearchArgs;
	type Output = String;

	fn description(&self) -> String {
		"The Government Publishing Office's documents: public laws, bills, the Federal Register, CRS reports, hearings and more, by keyword and optionally by collection, most recently published first. Limited under the demo key; set api_data_gov in [keys].".to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["query"],"properties":{
			"query":{"type":"string","description":"Words, a phrase in quotes, or a filter as GovInfo takes it, such as publishdate:range(2026-01-01,2026-12-31)"},
			"collection":{"type":"string","description":"A collection's code: PLAW, BILLS, FR, CRS, CHRG, AUTH; all collections when omitted"},
			"limit":{"type":"integer","description":"How many documents: 1 to 50, 10 by default"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		govinfo_search_in(&args, &Endpoints::live(), &keys()).await
	}
}

#[cfg(test)]
mod tests {
	use super::super::tests::UNAUTHORIZED;
	use super::*;
	use crate::http::standin;

	const GOVINFO: &str = r#"{"count":3717,"offsetMark":"AoE/abc","results":[
{"title":"Public Law 118-5","packageId":"PLAW-118-5","granuleId":"PLAW-118-5","lastModified":"2024-04-01T00:00:00Z","governmentAuthor":["Congress","House of Representatives"],"dateIssued":"2024-03-23","collectionCode":"PLAW","download":{"pdfLink":"https://api.govinfo.gov/packages/PLAW-118-5/pdf/PLAW-118-5"}},
{"title":"Hearing: Hypersonics","packageId":"CHRG-118hhrg","granuleId":"CHRG-118hhrg","dateIssued":"2024-06-01","collectionCode":"CHRG","download":{}}
]}"#;

	#[tokio::test]
	async fn govinfo_documents_are_shown_with_the_address_that_needs_no_key() {
		let (base, seen) = standin::serve(vec![
			standin::route("/govinfo", 200, "application/json", GOVINFO),
			standin::route(
				"/govinfo-busy",
				429,
				"application/json",
				r#"{"error":{"code":"OVER_RATE_LIMIT","message":"You have exceeded your rate limit for FAKEGOVKEY0123456789"}}"#,
			),
			standin::route(
				"/govinfo-unauthorized",
				403,
				"application/json",
				UNAUTHORIZED,
			),
		]);
		let args = GovinfoSearchArgs {
			query: "hypersonic".to_string(),
			collection: Some("plaw".to_string()),
			limit: Some(2),
		};
		let found = govinfo_search_in(
			&args,
			&Endpoints {
				govinfo: format!("{base}/govinfo"),
				..Endpoints::live()
			},
			&Keys::default(),
		)
		.await
		.unwrap();
		for said in [
			"govinfo_search: \"hypersonic\" in collection PLAW · GovInfo · asked ",
			"with the demo key, which is slow and limited · GovInfo counts 3717 · 2 shown, most recently published first\n",
			"1. PLAW-118-5 · 2024-03-23 · PLAW · Public Law 118-5 · Congress; House of Representatives\n   https://www.govinfo.gov/content/pkg/PLAW-118-5/pdf/PLAW-118-5.pdf\n",
			"2. CHRG-118hhrg · 2024-06-01 · CHRG · Hearing: Hypersonics\n   https://www.govinfo.gov/content/pkg/CHRG-118hhrg/pdf/CHRG-118hhrg.pdf\n",
		] {
			assert!(found.contains(said), "missing {said:?} in\n{found}");
		}
		let asked = seen.lock().unwrap().clone();
		assert!(
			asked[0].starts_with("POST /govinfo?api_key=DEMO_KEY HTTP/1.1 | "),
			"{asked:?}"
		);
		for sent in [
			"\"query\":\"collection:PLAW hypersonic\"",
			"\"pageSize\":2",
			"\"field\":\"publishdate\"",
		] {
			assert!(asked[0].contains(sent), "not sent: {sent} in {asked:?}");
		}

		let keys = Keys {
			api_data_gov: Some("FAKEGOVKEY0123456789".to_string()),
			..Keys::default()
		};
		let busy = govinfo_search_in(
			&GovinfoSearchArgs {
				query: "hypersonic".to_string(),
				collection: None,
				limit: None,
			},
			&Endpoints {
				govinfo: format!("{base}/govinfo-busy"),
				..Endpoints::live()
			},
			&keys,
		)
		.await
		.expect_err("limited")
		.to_string();
		assert!(
			busy.contains("GovInfo is limiting the `api_data_gov` key"),
			"{busy}"
		);
		assert!(!busy.contains("FAKEGOVKEY"), "{busy}");

		let refused = govinfo_search_in(
			&GovinfoSearchArgs {
				query: "hypersonic".to_string(),
				collection: None,
				limit: None,
			},
			&Endpoints {
				govinfo: format!("{base}/govinfo-unauthorized"),
				..Endpoints::live()
			},
			&keys,
		)
		.await
		.expect_err("unauthorized")
		.to_string();
		assert!(
			refused.contains(
				"GovInfo would not take the `api_data_gov` key (403, the key is not \
							 authorized for this API)"
			),
			"{refused}"
		);
		assert!(!refused.contains("FAKEGOVKEY"), "{refused}");
	}

	#[tokio::test]
	async fn a_sort_the_source_does_not_take_is_asked_again_without() {
		let (base, seen) = standin::serve(vec![standin::route(
			"/govinfo-bad-sort",
			500,
			"application/json",
			r#"{"message":"Oops, Something went wrong"}"#,
		)]);
		let url = format!("{base}/govinfo-bad-sort?api_key=DEMO_KEY");
		let send = |url: String, body: Value| -> Sending {
			Box::pin(async move { post(&url, &body).await })
		};
		let found = govinfo_search_with(
			&GovinfoSearchArgs {
				query: "hypersonic".to_string(),
				collection: None,
				limit: Some(2),
			},
			&url,
			&Keys::default(),
			&send,
		)
		.await;
		// The second ask was as plain as the first was sorted, and it failed the same way.
		let refused = found.expect_err("the source is down");
		assert!(refused.to_string().contains("answered 500"), "{refused}");
		assert!(!refused.to_string().contains("DEMO_KEY"), "{refused}");
		let asked = seen.lock().unwrap().clone();
		assert_eq!(asked.len(), 2, "{asked:?}");
		assert!(asked[0].contains("\"sorts\""), "{asked:?}");
		assert!(!asked[1].contains("sorts"), "{asked:?}");
	}

	#[tokio::test]
	async fn a_collection_that_narrows_to_nothing_is_asked_again_over_every_collection() {
		let keys = Keys::default();
		let send = |_: String, body: Value| -> Sending {
			let found = if body["query"]
				.as_str()
				.is_some_and(|query| query.starts_with("collection:"))
			{
				r#"{"count":0,"offsetMark":null,"results":[]}"#
			} else {
				GOVINFO
			};
			Box::pin(async move {
				Ok(http::Answer {
					status: 200,
					final_url: String::new(),
					content_type: "application/json".to_string(),
					body: found.as_bytes().to_vec(),
					truncated: false,
				})
			})
		};
		let found = govinfo_search_with(
			&GovinfoSearchArgs {
				query: "hypersonic".to_string(),
				collection: Some("CRS".to_string()),
				limit: Some(2),
			},
			"https://example.test/govinfo?api_key=DEMO_KEY",
			&keys,
			&send,
		)
		.await
		.unwrap();
		assert!(
			found.contains("govinfo_search: \"hypersonic\" · GovInfo · asked "),
			"{found}"
		);
		assert!(
			found.contains(
				"nothing in collection CRS holds the search; GovInfo counts 3717 in all collections · 2 shown"
			),
			"{found}"
		);
		assert!(
			found.contains("1. PLAW-118-5 · 2024-03-23 · PLAW"),
			"{found}"
		);
	}
}
