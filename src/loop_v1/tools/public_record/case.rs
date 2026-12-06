//! `case_lookup`: a US court case through CourtListener, by citation or docket number, with the
//! token of the configuration in its header and never in what is said back.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{Endpoints, PATIENCE, http, json_of, limit_of_between};
use crate::loop_v1::tools::osint::cut;
use crate::loop_v1::{dotenv::Keys, keys::keys, memory::now};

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

impl Tool for CaseLookup {
	const NAME: &'static str = "case_lookup";
	type Error = ToolExecutionError;
	type Args = CaseLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"US court cases by citation or docket number through CourtListener's case law search: the court, the date decided, the citations, the judge, and where the opinion begins. Needs a free token in [keys] as `courtlistener`. It does not look up later treatment or say that a case is still good law."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"citation":{"type":"string","description":"A citation, such as 347 U.S. 483"},
			"docket":{"type":"string","description":"A docket number, such as 21-476"},
			"limit":{"type":"integer","description":"The most cases to show; 5 unless asked, 20 at most"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		case_lookup_in(&args, &Endpoints::live(), &keys()).await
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
mod tests {
	use super::*;
	use crate::loop_v1::tools::http::standin;

	const SEARCH: &str = r#"{"count":2343,"next":null,"previous":null,"results":[
{"absolute_url":"/opinion/6613686/foo-v-foo/","caseName":"Foo v. Foo","citation":["101 Haw. 235","65 P.3d 182"],"court":"Hawaii Intermediate Court of Appeals","dateFiled":"2003-01-10","docketNumber":"24158","judge":"","status":"Published","opinions":[{"id":6489975,"type":"lead-opinion","snippet":"\nAffirmed in part, reversed in part, vacated and remanded\n"}]},
{"absolute_url":"https://www.courtlistener.com/opinion/105221/brown-v-board-of-education/","caseName":"Brown v. Board of Education","citation":["347 U.S. 483","74 S. Ct. 686"],"court":"Supreme Court of the United States","dateFiled":"1954-05-17","docketNumber":"1","judge":"Warren","status":"Published","opinions":[{"id":1,"type":"lead-opinion","snippet":"<mark>Segregation</mark> of children in public   schools solely on the basis of race deprives children of the minority group"}]}]}"#;

	fn cases(
		citation: Option<&str>,
		docket: Option<&str>,
		limit: Option<usize>,
	) -> CaseLookupArgs {
		CaseLookupArgs {
			citation: citation.map(str::to_string),
			docket: docket.map(str::to_string),
			limit,
		}
	}

	#[tokio::test]
	async fn a_case_is_searched_by_citation_with_the_token_in_its_header() {
		let (base, seen) = standin::serve(vec![
			standin::route("/search", 200, "application/json", SEARCH),
			standin::route(
				"/unauthorized",
				401,
				"application/json",
				r#"{"detail":"Invalid token"}"#,
			),
		]);
		let (search, unauthorized) = (
			Endpoints {
				courtlistener: format!("{base}/search"),
				..Endpoints::live()
			},
			Endpoints {
				courtlistener: format!("{base}/unauthorized"),
				..Endpoints::live()
			},
		);
		let said = case_lookup_in(
			&cases(Some("347 U.S. 483"), None, None),
			&search,
			&Keys::default(),
		)
		.await
		.expect_err("no token");
		assert!(
			said.to_string().contains(
				"CourtListener needs a token: set `courtlistener` in [keys] in the configuration"
			),
			"{said}"
		);
		let keys = Keys {
			courtlistener: Some("token-123456789".to_string()),
			..Keys::default()
		};
		let out = case_lookup_in(&cases(Some(" 347   U.S. 483 "), None, None), &search, &keys)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.starts_with(
				"case_lookup: 347 U.S. 483 · CourtListener counts 2343 · 2 shown · asked "
			),
			"{out}"
		);
		assert!(
			out.contains(
				"2. Brown v. Board of Education · Supreme Court of the United States · decided \
				 1954-05-17 · Warren · Published · cited 347 U.S. 483; 74 S. Ct. 686\n   \
				 https://www.courtlistener.com/opinion/105221/brown-v-board-of-education/\n   \
				 Segregation of children in public schools solely on the basis of race deprives \
				 children of the minority group\n"
			),
			"{out}"
		);
		assert!(
			out.contains(
				"1. Foo v. Foo · Hawaii Intermediate Court of Appeals · decided 2003-01-10 · \
				 Published · cited 101 Haw. 235; 65 P.3d 182\n   \
				 https://www.courtlistener.com/opinion/6613686/foo-v-foo/\n   Affirmed in part, \
				 reversed in part, vacated and remanded\n"
			),
			"{out}"
		);
		assert!(!out.contains("none of these is cited"), "{out}");
		let seen = seen.lock().unwrap().clone();
		assert!(
			seen.iter()
				.any(|line| line.contains("q=citation%3A%28%22347+U.S.+483%22%29&type=o")),
			"{seen:?}"
		);
		assert!(
			seen.iter()
				.any(|line| line.contains("authorization: Token token-123456789")),
			"{seen:?}"
		);
		// A citation none of the results carries is said to be missing.
		let out = case_lookup_in(&cases(Some("999 U.S. 1"), None, None), &search, &keys)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.contains("none of these is cited as 999 U.S. 1: they are the nearest"),
			"{out}"
		);
		// A docket is asked of its own field.
		let out = case_lookup_in(&cases(None, Some("24158"), Some(1)), &search, &keys)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.starts_with(
				"case_lookup: 24158 · CourtListener counts 2343 · 1 shown · asked "
			),
			"{out}"
		);
		// A token the source refuses is refused, without the token in what is said.
		let said = case_lookup_in(
			&cases(Some("347 U.S. 483"), None, None),
			&unauthorized,
			&keys,
		)
		.await
		.expect_err("refused");
		let said = said.to_string();
		assert!(said.contains("CourtListener answered 401:"), "{said}");
		assert!(!said.contains("token-123456789"), "{said}");
	}

	#[tokio::test]
	async fn what_cannot_be_looked_up_says_what_to_give() {
		let (base, _seen) = standin::serve(vec![standin::route(
			"/search",
			200,
			"application/json",
			SEARCH,
		)]);
		let endpoints = Endpoints {
			courtlistener: format!("{base}/search"),
			..Endpoints::live()
		};
		let keys = Keys {
			courtlistener: Some("token-123456789".to_string()),
			..Keys::default()
		};
		let both = cases(Some("347 U.S. 483"), Some("21-476"), None);
		assert!(
			refused(&endpoints, &keys, &both)
				.await
				.contains("give `citation` or `docket`, not both")
		);
		let neither = cases(None, None, None);
		assert!(
			refused(&endpoints, &keys, &neither)
				.await
				.contains("give a citation, such as 347 U.S. 483, or a docket number")
		);
		let quoted = cases(Some("347 \"U.S.\" 483"), None, None);
		assert!(
			refused(&endpoints, &keys, &quoted)
				.await
				.contains("at most 100 characters, without quotes")
		);
		let many = cases(None, Some("21-476"), Some(21));
		assert!(
			refused(&endpoints, &keys, &many)
				.await
				.contains("limit must be 1..=20, not 21")
		);
	}

	/// What `case_lookup` says when it refuses an ask.
	async fn refused(endpoints: &Endpoints, keys: &Keys, args: &CaseLookupArgs) -> String {
		case_lookup_in(args, endpoints, keys)
			.await
			.expect_err("refused")
			.to_string()
	}
}
