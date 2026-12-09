use super::case::{CaseLookupArgs, case_lookup_in};
use super::congress::{CongressSearchArgs, congress_search_in};
use super::contract::{ContractLookupArgs, contract_lookup_in};
use super::crs::{CrsSearchArgs, crs_search_in};
use super::edgar::{EdgarFilingArgs, edgar_filing_in};
use super::govinfo::{GovinfoSearchArgs, govinfo_search_in};
use super::*;
use refinery_base::keys::keys;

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
