use super::*;
use crate::http::standin;

const TICKERS: &str = r#"{"0":{"cik_str":320193,"ticker":"AAPL","title":"Apple Inc."},
"1":{"cik_str":789019,"ticker":"MSFT","title":"MICROSOFT CORP"},
"2":{"cik_str":1018963,"ticker":"AMD","title":"ADVANCED MICRO DEVICES INC"},
"3":{"cik_str":1800,"ticker":"ABXB","title":"BANCO ABXB S.A."}}"#;

const SUBMISSIONS: &str = r#"{"cik":320193,"entityType":"operating","sic":3571,"sicDescription":"Electronic Computers","name":"Apple Inc.","tickers":["AAPL"],"exchanges":["Nasdaq"],"ein":"94-2408112","stateOfIncorporation":"CA","fiscalYearEnd":"0930",
"filings":{"recent":{"accessionNumber":["0000320193-25-000079","0000320193-25-000012","0000320193-24-000106","0000320193-24-000112"],
"filingDate":["2025-10-31","2025-07-31","2024-11-01","2024-10-04"],
"reportDate":["2025-09-27","2025-06-28","2024-09-28",""],
"form":["10-K","10-Q","10-K","8-K"],
"primaryDocument":["aapl-20250927.htm","aapl-20250628.htm","aapl-20240928.htm","aapl-8k_20241004.htm"]},"files":[]}}"#;

const CONTACT: &str = "Ada Lovelace ada@example.com";

fn edgar(base: &str) -> Endpoints {
	Endpoints {
		edgar: base.to_string(),
		..Endpoints::live()
	}
}

fn filing(company: &str, form: Option<&str>, limit: Option<usize>) -> EdgarFilingArgs {
	EdgarFilingArgs {
		company: company.to_string(),
		form: form.map(str::to_string),
		limit,
	}
}

#[tokio::test]
async fn a_company_s_filings_are_read_as_the_declared_program() {
	let (base, seen) = standin::serve(vec![
		standin::route(
			"/files/company_tickers.json",
			200,
			"application/json",
			TICKERS,
		),
		standin::route(
			"/submissions/CIK0000320193.json",
			200,
			"application/json",
			SUBMISSIONS,
		),
	]);
	let endpoints = edgar(&base);
	let refused = edgar_filing_in(&filing("AAPL", None, None), &endpoints, &Keys::default())
		.await
		.expect_err("no contact");
	assert!(
		refused.to_string().contains(
			"set `edgar_contact` in [keys] in the configuration, as \"Name email@example.com\""
		),
		"{refused}"
	);
	let keys = Keys {
		edgar_contact: Some(CONTACT.to_string()),
		..Keys::default()
	};
	let out = edgar_filing_in(&filing(" aapl ", None, None), &endpoints, &keys)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.starts_with(
			"edgar_filing: Apple Inc. · CIK 320193 · Nasdaq · Electronic Computers · \
				 incorporated in CA · fiscal year ends 0930 · asked "
		),
		"{out}"
	);
	assert!(
		out.contains(&format!(
			"every form: 4 in the recent filings (about a year of them), the first 4 shown, \
				 the latest filed first\n1. 10-K · period 2025-09-27 · filed 2025-10-31 · \
				 0000320193-25-000079 · {base}/Archives/edgar/data/320193/000032019325000079/\
				 aapl-20250927.htm\n"
		)),
		"{out}"
	);
	// A form is matched without its hyphen, and an amendment would follow it.
	let out = edgar_filing_in(&filing("AAPL", Some("10k"), Some(1)), &endpoints, &keys)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.contains(
			"10-K with its amendments: 2 in the recent filings (about a year of them), the \
				 first 1 shown"
		) && !out.contains("10-Q")
			&& !out.contains("0000320193-24-000106"),
		"{out}"
	);
	let seen = seen.lock().unwrap();
	assert!(
		seen.iter()
			.any(|line| line.contains(&format!("user-agent: refinery/1 ({CONTACT})"))),
		"{seen:?}"
	);
}

#[tokio::test]
async fn a_company_is_found_by_cik_by_name_or_not_at_all() {
	let (base, seen) = standin::serve(vec![
		standin::route(
			"/files/company_tickers.json",
			200,
			"application/json",
			TICKERS,
		),
		standin::route(
			"/submissions/CIK0000320193.json",
			200,
			"application/json",
			SUBMISSIONS,
		),
	]);
	let endpoints = edgar(&base);
	let keys = Keys {
		edgar_contact: Some(CONTACT.to_string()),
		..Keys::default()
	};
	// A CIK needs no list.
	let out = edgar_filing_in(&filing("0000320193", Some("8-K"), None), &endpoints, &keys)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.contains("8-K with its amendments: 1 in the recent filings")
			&& out.contains("4. 8-K · period none named · filed 2024-10-04")
			|| out.contains(". 8-K · period none named · filed 2024-10-04"),
		"{out}"
	);
	let seen = seen.lock().unwrap().clone();
	assert!(
		!seen.iter().any(|line| line.contains("company_tickers")),
		"a CIK is asked of the filings alone: {seen:?}"
	);
	// A name that begins the words asked, when only one does.
	let many = no_one(&endpoints, &keys, "a").await;
	assert!(
		many.contains("EDGAR's list has more than one company by \"a\": Apple Inc. (320193)")
			&& many.contains("ADVANCED MICRO DEVICES INC (1018963)"),
		"{many}"
	);
	let none = no_one(&endpoints, &keys, "zzzz").await;
	assert!(
		none.contains("EDGAR's list of tickers has no \"zzzz\""),
		"{none}"
	);
}

#[tokio::test]
async fn what_the_sec_refuses_is_said_without_a_key_in_it() {
	let (base, _seen) = standin::serve(vec![standin::route(
		"/files/company_tickers.json",
		403,
		"text/html",
		"Undeclared Automated Tool",
	)]);
	let endpoints = edgar(&base);
	let keys = Keys {
		edgar_contact: Some(format!("{CONTACT}\nsecond line")),
		..Keys::default()
	};
	let said = edgar_filing_in(&filing("AAPL", None, None), &endpoints, &keys)
		.await
		.expect_err("two lines");
	assert!(
		said.to_string()
			.contains("edgar_contact is one line of at most 120 characters"),
		"{said}"
	);
	let keys = Keys {
		edgar_contact: Some(CONTACT.to_string()),
		..Keys::default()
	};
	let said = edgar_filing_in(&filing("AAPL", None, None), &endpoints, &keys)
		.await
		.expect_err("refused");
	let said = said.to_string();
	assert!(
		said.contains("the SEC answered 403: Undeclared Automated Tool")
			&& said.contains("ten requests a second"),
		"{said}"
	);
	let said = edgar_filing_in(&filing("AAPL", None, Some(101)), &endpoints, &keys)
		.await
		.expect_err("too many");
	assert!(
		said.to_string().contains("limit must be 1..=100, not 101"),
		"{said}"
	);
}

/// What `edgar_filing` says when no one company is meant.
async fn no_one(endpoints: &Endpoints, keys: &Keys, company: &str) -> String {
	edgar_filing_in(&filing(company, None, None), endpoints, keys)
		.await
		.expect_err("not one company")
		.to_string()
}
