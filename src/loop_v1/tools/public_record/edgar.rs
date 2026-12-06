//! `edgar_filing`: a US public company's filings at the SEC, read as the program the
//! configuration declares, with the company found by ticker, CIK or name.

use std::{
	sync::Arc,
	time::{Duration, Instant},
};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;
use url::Url;

use super::{Endpoints, clean, http, json_of};
use crate::loop_v1::tools::osint_lookup::under;
use crate::loop_v1::{dotenv::Keys, keys::keys, memory::now};

/// How long the SEC's list of tickers is held for, in this process.
const TICKERS_FRESH: Duration = Duration::from_secs(86_400);
/// The most filings one answer shows.
const MAX_FILINGS: usize = 100;

#[derive(Debug, Clone, Deserialize)]
pub struct EdgarFilingArgs {
	/// A ticker, a CIK or a company's name as the SEC writes it, such as `AAPL`, `320193` or
	/// `Apple Inc.`.
	pub company: String,
	/// A form, such as `10-K`, `10-Q`, `8-K` or `DEF 14A`. Its amendments too. Every form when
	/// omitted.
	#[serde(default)]
	pub form: Option<String>,
	/// The most filings to show: 20 unless asked, 100 at most.
	#[serde(default)]
	pub limit: Option<usize>,
}

pub struct EdgarFiling;

impl Tool for EdgarFiling {
	const NAME: &'static str = "edgar_filing";
	type Error = ToolExecutionError;
	type Args = EdgarFilingArgs;
	type Output = String;

	fn description(&self) -> String {
		"A US public company's filings at the SEC by ticker, CIK or name: each filing's form, period, date filed and a link to its document. Needs `edgar_contact` in [keys]: the SEC answers a program only when its User-Agent says who to contact."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["company"],"properties":{
			"company":{"type":"string","description":"A ticker, a CIK or a company's name, such as AAPL"},
			"form":{"type":"string","description":"10-K, 10-Q, 8-K, DEF 14A; amendments too. Every form when omitted"},
			"limit":{"type":"integer","description":"The most filings to show; 20 unless asked, 100 at most"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		edgar_filing_in(&args, &Endpoints::live(), &keys()).await
	}
}

/// What the SEC asks a program to say it is, and who to contact. It refuses a request that
/// declares none, so one is refused here first.
fn agent(keys: &Keys) -> Result<String, ToolExecutionError> {
	let contact = keys
		.get("edgar_contact")
		.map(str::trim)
		.filter(|contact| !contact.is_empty())
		.ok_or_else(|| {
			ToolExecutionError::other(
				"the SEC answers a program only when its User-Agent names a contact: set \
				 `edgar_contact` in [keys] in the configuration, as \"Name email@example.com\"",
			)
		})?;
	if contact.chars().count() > 120 || contact.contains(['\n', '\r']) {
		return Err(ToolExecutionError::other(
			"edgar_contact is one line of at most 120 characters",
		));
	}
	Ok(format!("refinery/1 ({contact})"))
}

/// One GET as the declared program.
async fn declared(url: &Url, agent: &str) -> Result<http::Answer, ToolExecutionError> {
	let client = http::builder()?
		.build()
		.map_err(|e| ToolExecutionError::other(format!("HTTP client setup failed: {e}")))?;
	http::read(
		http::send(
			client.get(url.as_str()).header("user-agent", agent),
			"application/json",
		)
		.await
		.map_err(clean)?,
		http::CAP,
	)
	.await
	.map_err(clean)
}

/// Why the SEC did not answer. It limits a program to ten requests a second.
fn edgar_refused(answer: &http::Answer) -> ToolExecutionError {
	if answer.status == 403 || answer.status == 429 {
		return ToolExecutionError::other(format!(
			"the SEC answered {}: {} — it allows a program ten requests a second, and refuses one \
			 whose User-Agent declares no contact (see `edgar_contact` in [keys]); wait a moment \
			 and ask again",
			answer.status,
			crate::loop_v1::keys::redacted(&http::first_words(&answer.body, 120))
		));
	}
	http::refused(answer)
}

/// The SEC's list of tickers, read once a day, kept for the source it was read from.
static TICKERS: Mutex<Option<(String, Instant, Arc<Value>)>> = Mutex::const_new(None);

/// A name as it is compared: lower case, one space between its words.
fn name_key(text: &str) -> String {
	text.to_ascii_lowercase()
		.split_whitespace()
		.collect::<Vec<_>>()
		.join(" ")
}

/// The CIK of the company asked for, and its name in the SEC's list when it has one there: by
/// CIK, by ticker, by its name, or as the one company whose name begins the words asked.
async fn cik_of(
	company: &str,
	endpoints: &Endpoints,
	agent: &str,
) -> Result<(u64, String), ToolExecutionError> {
	let company = company.trim();
	if !company.is_empty()
		&& company.len() <= 10
		&& company.chars().all(|c| c.is_ascii_digit())
	{
		let cik: u64 = company
			.parse()
			.map_err(|_| ToolExecutionError::other("a CIK is at most ten digits"))?;
		return Ok((cik, String::new()));
	}
	let url = under(&endpoints.edgar, "/files/company_tickers.json")?;
	let mut held = TICKERS.lock().await;
	let list = match held.as_mut().filter(|(asked, read_at, _)| {
		*asked == url.as_str() && read_at.elapsed() < TICKERS_FRESH
	}) {
		Some((_, _, list)) => Arc::clone(list),
		None => {
			let answer = declared(&url, agent).await?;
			if !answer.ok() {
				return Err(edgar_refused(&answer));
			}
			let list = Arc::new(json_of(&answer)?);
			*held = Some((url.to_string(), Instant::now(), Arc::clone(&list)));
			list
		}
	};
	let entries = || {
		list.as_object()
			.into_iter()
			.flatten()
			.filter_map(|(_, entry)| {
				Some((
					entry["cik_str"].as_u64()?,
					entry["title"].as_str().unwrap_or("").to_string(),
					entry["ticker"].as_str().unwrap_or("").to_string(),
				))
			})
			.collect::<Vec<_>>()
	};
	let wanted = name_key(company);
	let mut found: Vec<(u64, String)> = entries()
		.into_iter()
		.filter(|(_, title, ticker)| {
			ticker.eq_ignore_ascii_case(company) || name_key(title) == wanted
		})
		.map(|(cik, title, _)| (cik, title))
		.collect();
	if found.is_empty() {
		let begins: Vec<(u64, String)> = entries()
			.into_iter()
			.filter(|(_, title, _)| {
				let title = name_key(title);
				!wanted.is_empty() && title.starts_with(&wanted) && title != wanted
			})
			.map(|(cik, title, _)| (cik, title))
			.collect();
		// More than one begins them, and each is named in the refusal.
		if !begins.is_empty() {
			found = begins;
		}
	}
	let named: Vec<String> = found
		.iter()
		.map(|(cik, title)| format!("{title} ({cik})"))
		.collect();
	match found.as_slice() {
		[(cik, title)] => Ok((*cik, title.clone())),
		[] => Err(ToolExecutionError::other(format!(
			"EDGAR's list of tickers has no {company:?}: give a ticker, a CIK, or a company's \
			 name as the SEC writes it"
		))),
		_ => Err(ToolExecutionError::other(format!(
			"EDGAR's list has more than one company by {company:?}: {}",
			named.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
		))),
	}
}

/// A form as it is compared: upper case, without its spaces and hyphens.
fn form_key(form: &str) -> String {
	form.trim().to_ascii_uppercase().replace([' ', '-'], "")
}

/// One filing of a company's recent list.
struct Filing {
	form: String,
	filed: String,
	period: String,
	accession: String,
	document: String,
}

pub async fn edgar_filing_in(
	args: &EdgarFilingArgs,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let agent = agent(keys)?;
	let shown = match args.limit {
		None => 20,
		Some(shown) if (1..=MAX_FILINGS).contains(&shown) => shown,
		Some(shown) => {
			return Err(ToolExecutionError::other(format!(
				"limit must be 1..={MAX_FILINGS}, not {shown}"
			)));
		}
	};
	let (cik, _) = cik_of(&args.company, endpoints, &agent).await?;
	let url = under(&endpoints.edgar, &format!("/submissions/CIK{cik:010}.json"))?;
	let answer = declared(&url, &agent).await?;
	if !answer.ok() {
		return Err(edgar_refused(&answer));
	}
	let value = json_of(&answer)?;
	let recent = &value["filings"]["recent"];
	let at = |key: &str, index: usize| {
		recent[key]
			.as_array()
			.and_then(|list| list.get(index))
			.and_then(Value::as_str)
			.unwrap_or("")
			.to_string()
	};
	let wanted = args
		.form
		.as_deref()
		.map(str::trim)
		.filter(|form| !form.is_empty())
		.map(form_key);
	let listed = recent["form"].as_array().map_or(0, Vec::len);
	let filings: Vec<Filing> = (0..listed)
		.filter_map(|index| {
			let form = at("form", index);
			let key = form_key(&form);
			// The form asked for, or one of its amendments, such as 10-K/A.
			let kept = wanted
				.as_ref()
				.is_none_or(|wanted| key == *wanted || key.starts_with(&format!("{wanted}/")));
			kept.then(|| Filing {
				form,
				filed: at("filingDate", index),
				period: at("reportDate", index),
				accession: at("accessionNumber", index),
				document: at("primaryDocument", index),
			})
		})
		.collect();
	let exchanges: Vec<&str> = value["exchanges"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(Value::as_str)
		.collect();
	let (count, shown_count) = (filings.len(), filings.len().min(shown));
	let mut out = format!(
		"edgar_filing: {} · CIK {cik} · {} · {} · incorporated in {} · fiscal year ends {} · asked {} · SEC EDGAR\n",
		value["name"].as_str().unwrap_or(""),
		if exchanges.is_empty() {
			"no exchange named".to_string()
		} else {
			exchanges.join(", ")
		},
		value["sicDescription"].as_str().unwrap_or("no SIC named"),
		value["stateOfIncorporation"].as_str().unwrap_or(""),
		value["fiscalYearEnd"].as_str().unwrap_or(""),
		now()
	);
	// A form is named as the filings spell it, without an amendment's suffix.
	let named = match (&wanted, filings.first()) {
		(None, _) => String::new(),
		(Some(wanted), None) => wanted.clone(),
		(Some(_), Some(first)) => {
			let canonical = first.form.split('/').next().unwrap_or(&first.form);
			format!("{canonical} with its amendments")
		}
	};
	out.push_str(&format!(
		"{}: {count} in the recent filings (about a year of them), the first {shown_count} shown, \
		 the latest filed first\n",
		if named.is_empty() {
			"every form"
		} else {
			&named
		}
	));
	let archive = format!(
		"{}/Archives/edgar/data/{cik}/",
		endpoints.edgar.trim_end_matches('/')
	);
	for (at, filing) in filings.iter().take(shown).enumerate() {
		let document = if filing.document.is_empty() {
			String::new()
		} else {
			format!(
				" · {archive}{}/{}",
				filing.accession.replace('-', ""),
				filing.document
			)
		};
		out.push_str(&format!(
			"{}. {} · period {} · filed {} · {}{}\n",
			at + 1,
			filing.form,
			if filing.period.is_empty() {
				"none named".to_string()
			} else {
				filing.period.clone()
			},
			filing.filed,
			filing.accession,
			document
		));
	}
	if filings.is_empty() {
		out.push_str("nothing to show: the recent filings hold no filing of that form\n");
	}
	out.push_str("a document is linked as EDGAR names it, the filing's primary one; earlier filings are in the files this answer does not read, each under its own address\n");
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::http::standin;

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
		let refused =
			edgar_filing_in(&filing("AAPL", None, None), &endpoints, &Keys::default())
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
			many.contains(
				"EDGAR's list has more than one company by \"a\": Apple Inc. (320193)"
			) && many.contains("ADVANCED MICRO DEVICES INC (1018963)"),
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
}
