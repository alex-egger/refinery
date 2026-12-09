//! `case_lookup`: a US court case through CourtListener, by citation or docket number, with the
//! token of the configuration in its header and never in what is said back.

use refinery_base::tool_impl;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{Endpoints, PATIENCE, http, json_of, limit_of_between};
use crate::osint::cut;
use refinery_base::dotenv::Keys;
use refinery_base::keys::keys;
use refinery_memory::now;

/// The most cases one answer shows.
const MAX_CASES: usize = 20;

#[derive(Debug, Clone, Deserialize)]
pub struct CaseLookupArgs {
	/// A citation, such as `347 U.S. 483` or `410 U.S. 113`.
	#[serde(default)]
	pub citation: Option<String>,
	/// A docket number, such as `21-476` or `1:21-cv-04015`.
	#[serde(default)]
	pub docket: Option<String>,
	/// The most cases to show: 5 unless asked, 20 at most.
	#[serde(default)]
	pub limit: Option<usize>,
}

pub struct CaseLookup;

tool_impl! {
	CaseLookup {
		name: "case_lookup",
		args: CaseLookupArgs,
		description: "US court cases by citation or docket number through CourtListener's case law search: the court, the date decided, the citations, the judge, and where the opinion begins. Needs a free token in [keys] as `courtlistener`. It does not look up later treatment or say that a case is still good law.",
		parameters: json!({"type":"object","properties":{
					"citation":{"type":"string","description":"A citation, such as 347 U.S. 483"},
					"docket":{"type":"string","description":"A docket number, such as 21-476"},
					"limit":{"type":"integer","description":"The most cases to show; 5 unless asked, 20 at most"}
				}}),
		call: args => case_lookup_in(&args, &Endpoints::live(), &keys()).await,
	}
}

/// A citation or a docket number as it is compared: one space between its words.
fn spaced(text: &str) -> String {
	text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An address CourtListener gives, which is on its own host when it begins with a slash.
fn case_url(address: &str) -> String {
	if address.starts_with('/') {
		format!("https://www.courtlistener.com{address}")
	} else {
		address.to_string()
	}
}

pub async fn case_lookup_in(
	args: &CaseLookupArgs,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let citation = args
		.citation
		.as_deref()
		.map(str::trim)
		.filter(|citation| !citation.is_empty());
	let docket = args
		.docket
		.as_deref()
		.map(str::trim)
		.filter(|docket| !docket.is_empty());
	// The field CourtListener's search reads, and the words asked of it.
	let (field, wanted) = match (citation, docket) {
		(Some(_), Some(_)) => {
			return Err(ToolExecutionError::other(
				"give `citation` or `docket`, not both",
			));
		}
		(Some(citation), None) => ("citation", citation),
		(None, Some(docket)) => ("docketNumber", docket),
		(None, None) => {
			return Err(ToolExecutionError::other(
				"give a citation, such as 347 U.S. 483, or a docket number",
			));
		}
	};
	let wanted = spaced(wanted);
	if wanted.chars().count() > 100 || wanted.contains(['"', '\\']) {
		return Err(ToolExecutionError::other(
			"a citation or a docket number is at most 100 characters, without quotes",
		));
	}
	let shown = limit_of_between(args.limit, MAX_CASES)?;
	let Some(token) = keys
		.get("courtlistener")
		.map(str::trim)
		.filter(|token| !token.is_empty())
	else {
		return Err(ToolExecutionError::other(
			"CourtListener needs a token: set `courtlistener` in [keys] in the configuration. A free \
			 one is at https://www.courtlistener.com/profile/api-token/",
		));
	};
	// Its search syntax reads a field by its name and a phrase in quotes.
	let mut url = Url::parse(&endpoints.courtlistener)
		.map_err(|e| ToolExecutionError::other(format!("invalid address: {e}")))?;
	url.query_pairs_mut()
		.append_pair("q", &format!("{field}:(\"{wanted}\")"))
		.append_pair("type", "o");
	let client = http::builder()?
		.timeout(PATIENCE)
		.build()
		.map_err(|e| ToolExecutionError::other(format!("HTTP client setup failed: {e}")))?;
	// Nothing a source says back is shown with the token in it.
	let hidden = |error: String| ToolExecutionError::other(keys.redact(&error));
	let answer = http::read(
		http::send(
			client
				.get(url.as_str())
				.header("authorization", format!("Token {token}")),
			"application/json",
		)
		.await
		.map_err(|e| hidden(e.to_string()))?,
		http::CAP,
	)
	.await
	.map_err(|e| hidden(e.to_string()))?;
	if answer.status == 401 || answer.status == 403 {
		return Err(hidden(format!(
			"CourtListener answered {}: {}",
			answer.status,
			http::first_words(&answer.body, 120)
		)));
	}
	if !answer.ok() {
		return Err(hidden(http::refused(&answer).to_string()));
	}
	let value = json_of(&answer)?;
	let count = value["count"].as_u64().unwrap_or(0);
	let results: Vec<Value> = value["results"].as_array().cloned().unwrap_or_default();
	let mut out = format!(
		"case_lookup: {wanted} · CourtListener counts {count} · {} shown · asked {} · its case law \
		 search, published opinions\n",
		results.len().min(shown),
		now()
	);
	let mut cited = false;
	for (at, case) in results.iter().take(shown).enumerate() {
		let text = |key: &str| case[key].as_str().unwrap_or("").trim().to_string();
		let citations: Vec<&str> = case["citation"]
			.as_array()
			.into_iter()
			.flatten()
			.filter_map(Value::as_str)
			.collect();
		if field == "citation" && citations.iter().any(|held| spaced(held) == wanted) {
			cited = true;
		}
		let judge = text("judge");
		out.push_str(&format!(
			"{}. {} · {} · decided {}{} · {}{}\n   {}\n",
			at + 1,
			text("caseName"),
			text("court"),
			if text("dateFiled").is_empty() {
				"on no date given".to_string()
			} else {
				text("dateFiled")
			},
			if judge.is_empty() {
				String::new()
			} else {
				format!(" · {judge}")
			},
			text("status"),
			if citations.is_empty() {
				String::new()
			} else {
				format!(" · cited {}", citations.join("; "))
			},
			case_url(&text("absolute_url"))
		));
		let snippet: String = case["opinions"][0]["snippet"]
			.as_str()
			.unwrap_or("")
			.replace("<mark>", "")
			.replace("</mark>", "");
		let snippet = spaced(&snippet);
		if !snippet.is_empty() {
			out.push_str(&format!("   {}\n", cut(&snippet, 280)));
		}
	}
	if field == "citation" && !cited {
		out.push_str(&format!(
			"none of these is cited as {wanted}: they are the nearest the search found, so check \
			 the citation\n"
		));
	}
	if results.is_empty() {
		out.push_str("nothing to show: check the citation or the docket number\n");
	}
	out.push_str("an opinion begins at its address. Later treatment is not looked up here, and nothing in this answer says a case is still good law\n");
	Ok(out)
}

#[cfg(test)]
mod tests;
