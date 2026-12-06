//! The public record: federal awards, bills, the documents the Government Publishing Office
//! keeps, the Congressional Research Service's reports, a public company's filings at the SEC,
//! and a court case through CourtListener.
//!
//! Each tool reads what a public source published, says which source and when, and ends with
//! the address to fetch for a citation. Where a source's own search did not narrow a list when
//! this was built, the match is made here on titles, and the answer says so.
//!
//! One file a tool, under this one: `contract`, `congress`, `govinfo`, `crs`, `edgar` and
//! `case`, with the helpers they share here.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rig::tool::ToolExecutionError;
use serde_json::Value;

use super::http;
use crate::loop_v1::dotenv::Keys;

mod case;
mod congress;
mod contract;
mod crs;
mod edgar;
mod govinfo;

pub use case::CaseLookup;
pub use congress::CongressSearch;
pub use contract::ContractLookup;
pub use crs::CrsSearch;
pub use edgar::EdgarFiling;
pub use govinfo::GovinfoSearch;

/// How long an answer from these sources may take. The Congress API under its demo key has
/// taken the better part of a minute.
const PATIENCE: Duration = Duration::from_secs(75);
/// The most any one tool shows.
const MAX_SHOWN: usize = 50;
const DEMO_KEY: &str = "DEMO_KEY";

/// The day as `YYYY-MM-DD`, `before` days before today.
fn day(before: u32) -> String {
	let secs = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|passed| passed.as_secs() as i64)
		.unwrap_or(0)
		- i64::from(before) * 86_400;
	civil(secs.div_euclid(86_400))
}

/// A day since the epoch as `YYYY-MM-DD`. Howard Hinnant's, from the calendar.
fn civil(days: i64) -> String {
	let z = days + 719_468;
	let era = z.div_euclid(146_097);
	let doe = z.rem_euclid(146_097);
	let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
	let y = yoe + era * 400;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let d = doy - (153 * mp + 2) / 5 + 1;
	let m = if mp < 10 { mp + 3 } else { mp - 9 };
	let y = if m <= 2 { y + 1 } else { y };
	format!("{y:04}-{m:02}-{d:02}")
}

/// The Congress in session on a day: the 119th in 2025 and 2026.
fn congress_of(day: &str) -> Option<u16> {
	let year: i64 = day.get(..4)?.parse().ok()?;
	u16::try_from((year - 1789) / 2 + 1).ok()
}

/// The words of an ask, in small letters, without the ones too short to mean anything.
pub(super) fn words_of(text: &str) -> Vec<String> {
	text.to_lowercase()
		.split(|c: char| !c.is_alphanumeric())
		.filter(|word| word.chars().count() >= 2)
		.map(str::to_string)
		.collect()
}

pub(super) fn holds_all(text: &str, words: &[String]) -> bool {
	let text = text.to_lowercase();
	words.iter().all(|word| text.contains(word.as_str()))
}

/// `1..=50`, `10` by default.
pub(super) fn limit_of(limit: Option<usize>) -> Result<usize, ToolExecutionError> {
	limit_of_between(limit, MAX_SHOWN)
}

fn limit_of_between(limit: Option<usize>, max: usize) -> Result<usize, ToolExecutionError> {
	match limit {
		None => Ok(10),
		Some(limit) if (1..=max).contains(&limit) => Ok(limit),
		Some(limit) => Err(ToolExecutionError::other(format!(
			"limit must be 1..={max}, not {limit}"
		))),
	}
}

/// An error with no key in it: a source's message sometimes repeats the address asked, key
/// and all.
fn clean(error: ToolExecutionError) -> ToolExecutionError {
	ToolExecutionError::other(crate::loop_v1::keys::redacted(&error.to_string()))
}

/// One GET, with the patience these sources need.
async fn get(url: &str, http1: bool) -> Result<http::Answer, ToolExecutionError> {
	let mut builder = http::builder()?.timeout(PATIENCE);
	if http1 {
		// The Congress API has hung on HTTP/2 here and answered on HTTP/1.1.
		builder = builder.http1_only();
	}
	let client = builder
		.build()
		.map_err(|e| ToolExecutionError::other(format!("HTTP client setup failed: {e}")))?;
	http::read(
		http::send(client.get(url), "application/json")
			.await
			.map_err(clean)?,
		http::CAP,
	)
	.await
	.map_err(clean)
}

/// One POST with a JSON body.
async fn post(url: &str, body: &Value) -> Result<http::Answer, ToolExecutionError> {
	let client = http::builder()?
		.timeout(PATIENCE)
		.build()
		.map_err(|e| ToolExecutionError::other(format!("HTTP client setup failed: {e}")))?;
	http::read(
		http::send(client.post(url).json(body), "application/json")
			.await
			.map_err(clean)?,
		http::CAP,
	)
	.await
	.map_err(clean)
}

/// What a source answered, as JSON.
fn json_of(answer: &http::Answer) -> Result<Value, ToolExecutionError> {
	serde_json::from_slice(&answer.body).map_err(|_| {
		ToolExecutionError::other("the source did not answer JSON as it was asked")
	})
}

/// The key for the two APIs that api.data.gov serves, and how the answer names it.
fn data_gov(keys: &Keys) -> (String, &'static str) {
	match keys.get("api_data_gov") {
		Some(key) => (key.to_string(), "the `api_data_gov` key"),
		None => (
			DEMO_KEY.to_string(),
			"the demo key, which is slow and limited",
		),
	}
}

/// What api.data.gov says of a key it will not take, with what to do about it. `None` when the
/// refusal is about something else. The shared demo key, past its limit, has answered both ways
/// from this machine: told to wait, and refused as unauthorized.
fn key_trouble(
	service: &str,
	how: &str,
	own: bool,
	status: u16,
	body: &str,
) -> Option<String> {
	if status == 429 || body.contains("OVER_RATE_LIMIT") {
		return Some(format!(
			"{service} is limiting {how}: wait a while, or set `api_data_gov` in [keys]"
		));
	}
	let unknown = status == 403
		&& (body.contains("API_KEY_UNAUTHORIZED") || body.contains("API_KEY_INVALID"));
	if !unknown {
		return None;
	}
	let advice = if own {
		"check at api.data.gov that the key is signed in to this API"
	} else {
		"the shared demo key is spent or paused for now, so wait a while, or set `api_data_gov` in [keys]"
	};
	Some(format!(
		"{service} would not take {how} (403, the key is not authorized for this API): {advice}"
	))
}

pub(crate) struct Endpoints {
	pub usaspending: String,
	pub congress: String,
	pub govinfo: String,
	pub everycrs: String,
	/// The SEC's host, for its list of tickers and for a company's filings.
	pub edgar: String,
	pub courtlistener: String,
}

impl Endpoints {
	pub(crate) fn live() -> Self {
		Self {
			usaspending: "https://api.usaspending.gov/api/v2/search/spending_by_award/"
				.to_string(),
			congress: "https://api.congress.gov/v3/bill".to_string(),
			govinfo: "https://api.govinfo.gov/search".to_string(),
			everycrs: "https://www.everycrsreport.com/reports.csv".to_string(),
			edgar: "https://www.sec.gov".to_string(),
			courtlistener: "https://www.courtlistener.com/api/rest/v4/search/".to_string(),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::case::{CaseLookupArgs, case_lookup_in};
	use super::congress::{CongressSearchArgs, congress_search_in};
	use super::contract::{ContractLookupArgs, contract_lookup_in};
	use super::crs::{CrsSearchArgs, crs_search_in};
	use super::edgar::{EdgarFilingArgs, edgar_filing_in};
	use super::govinfo::{GovinfoSearchArgs, govinfo_search_in};
	use super::*;
	use crate::loop_v1::keys::keys;

	/// What api.data.gov answered the shared demo key on 2026-12-06, a minute after a 429.
	pub(super) const UNAUTHORIZED: &str = r#"{"error":{"code":"API_KEY_UNAUTHORIZED","message":"The api_key supplied is not authorized to access the given service. Contact us for assistance: https://api.data.gov:443"}}"#;

	pub(super) fn ask(query: &str) -> CrsSearchArgs {
		CrsSearchArgs {
			query: query.to_string(),
			limit: None,
		}
	}

	#[test]
	fn a_day_and_a_congress_are_worked_out_from_the_calendar() {
		assert_eq!(civil(0), "1970-01-01");
		assert_eq!(civil(20_792), "2026-12-05");
		assert_eq!(congress_of("2026-12-05"), Some(119));
		assert_eq!(congress_of("2025-01-03"), Some(119));
		assert_eq!(congress_of("2027-03-01"), Some(120));
		assert_eq!(congress_of("1999-01-01"), Some(106));
		assert_eq!(congress_of("abcd-01-01"), None);
		assert!(day(0).as_str() > "2020-01-01");
		assert!(day(365) < day(0));
	}

	#[test]
	fn words_are_small_and_short_ones_do_not_count() {
		assert_eq!(
			words_of("Missile  Defense, HR-2 a"),
			["missile", "defense", "hr"]
		);
		assert!(words_of("!!! a I").is_empty());
	}

	/// Live, run by hand. Each answers only with its own key: `edgar_contact` for the SEC and
	/// `courtlistener` for CourtListener, read from the configuration of this run.
	#[tokio::test]
	#[ignore = "makes real network requests"]
	async fn live_filing_and_case() {
		let keys = keys();
		let endpoints = Endpoints::live();
		let filings = edgar_filing_in(
			&EdgarFilingArgs {
				company: "LMT".to_string(),
				form: Some("10-K".to_string()),
				limit: Some(3),
			},
			&endpoints,
			&keys,
		)
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- filings\n{filings}");
		let case = case_lookup_in(
			&CaseLookupArgs {
				citation: Some("347 U.S. 483".to_string()),
				docket: None,
				limit: Some(3),
			},
			&endpoints,
			&keys,
		)
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- case\n{case}");
	}

	/// Live smoke, run by hand, with no key: `cargo test --locked -- --ignored live_public`
	#[tokio::test]
	#[ignore = "makes real network requests, slowly"]
	async fn live_public_record_without_a_key() {
		let endpoints = Endpoints::live();
		let today = day(0);
		let started = std::time::Instant::now();
		let awards = contract_lookup_in(
			&ContractLookupArgs {
				recipient: Some("Lockheed Martin".to_string()),
				agency: None,
				naics: None,
				year: Some(2026),
				limit: Some(5),
			},
			&endpoints,
			&today,
		)
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- awards, {:?}\n{awards}", started.elapsed());
		let started = std::time::Instant::now();
		let bills = congress_search_in(
			&CongressSearchArgs {
				query: "missile defense".to_string(),
				bill_type: None,
				congress: None,
				limit: Some(5),
			},
			&endpoints,
			&Keys::default(),
			&today,
		)
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- bills, {:?}\n{bills}", started.elapsed());
		let started = std::time::Instant::now();
		let docs = govinfo_search_in(
			&GovinfoSearchArgs {
				query: "hypersonic".to_string(),
				collection: Some("PLAW".to_string()),
				limit: Some(3),
			},
			&endpoints,
			&Keys::default(),
		)
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- documents, {:?}\n{docs}", started.elapsed());
		let started = std::time::Instant::now();
		let reports = crs_search_in(&ask("missile defense"), &endpoints, None)
			.await
			.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- reports, {:?}\n{reports}", started.elapsed());
	}
}
