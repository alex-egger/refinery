//! `crs_search`: the Congressional Research Service's reports, by title or by number, through
//! EveryCRSReport's index of every current report.

use std::path::Path;

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Endpoints, PATIENCE, holds_all, limit_of, words_of};
use crate::loop_v1::memory::now;
use crate::loop_v1::tools::kept::{Kept, Spec, cache_dir};

#[derive(Debug, Clone, Deserialize)]
pub struct CrsSearchArgs {
	/// Words that a report's title must hold, all of them; or a report's number, such as
	/// R47639 or IF13067.
	pub query: String,
	/// How many reports, newest first: 1 to 50, 10 by default.
	pub limit: Option<usize>,
}

/// One report as EveryCRSReport's index lists it.
struct Report {
	number: String,
	date: String,
	title: String,
}

/// EveryCRSReport's index of the Congressional Research Service's reports.
struct Index {
	reports: Vec<Report>,
	/// The newest date in the index.
	newest: String,
}

/// How the index is read: 7 MB, and it may take its time.
const CRS_READ: Spec = Spec {
	patience: PATIENCE,
	max: 32 * 1024 * 1024,
	accept: "text/csv, */*;q=0.5",
};

static CRS: Kept<Index> = Kept::new();

/// The index's CSV: `number,url,sha1,latestPubDate,title,latestPDF,latestHTML`.
fn crs(text: &str) -> Result<Index, String> {
	let mut reader = csv::ReaderBuilder::new()
		.has_headers(true)
		.flexible(true)
		.from_reader(text.as_bytes());
	let mut reports = Vec::new();
	for record in reader.records() {
		let record =
			record.map_err(|error| format!("the index's CSV could not be read: {error}"))?;
		let cell = |at: usize| record.get(at).unwrap_or_default().trim().to_string();
		reports.push(Report {
			number: cell(0),
			date: cell(3),
			title: cell(4),
		});
	}
	if reports.is_empty() {
		return Err("the index holds no report".to_string());
	}
	let newest = reports
		.iter()
		.map(|report| report.date.as_str())
		.max()
		.unwrap_or_default()
		.to_string();
	Ok(Index { reports, newest })
}

/// The report on congress.gov's own site, by the prefix of its number.
fn crs_pdf(number: &str) -> String {
	let prefix: String = number
		.chars()
		.take_while(|c| c.is_ascii_alphabetic())
		.collect();
	if prefix.is_empty() {
		return String::new();
	}
	format!("https://crsreports.congress.gov/product/pdf/{prefix}/{number}")
}

pub async fn crs_search_in(
	args: &CrsSearchArgs,
	endpoints: &Endpoints,
	dir: Option<&Path>,
) -> Result<String, ToolExecutionError> {
	let query = args.query.trim();
	if query.is_empty() {
		return Err(ToolExecutionError::other("query is empty"));
	}
	let limit = limit_of(args.limit)?;
	let dir = dir.map_or_else(|| cache_dir("public-record"), Path::to_path_buf);
	let (index, stale) = CRS
		.get(&endpoints.everycrs, &dir.join("crs.csv"), CRS_READ, crs)
		.await?;

	// A report's number finds that report; anything else is matched on titles.
	let number = query.to_uppercase();
	let by_number = index
		.reports
		.iter()
		.find(|report| report.number.eq_ignore_ascii_case(&number));
	let (hits, how) = match by_number {
		Some(report) => (vec![report], "by its number".to_string()),
		None => {
			let words = words_of(query);
			if words.is_empty() {
				return Err(ToolExecutionError::other(
					"query needs a word of two letters or more, or a report's number",
				));
			}
			let mut hits: Vec<&Report> = index
				.reports
				.iter()
				.filter(|report| holds_all(&report.title, &words))
				.collect();
			// A report that was reissued keeps its last date; the newest of those is first.
			hits.sort_by(|a, b| b.date.cmp(&a.date));
			let count = hits.len();
			hits.truncate(limit);
			(
				hits,
				format!("{count} title(s) hold every word, newest first"),
			)
		}
	};

	let mut out = format!(
		"crs_search: {:?} · EveryCRSReport's index of {} reports, newest dated {}{} · asked {}\n",
		args.query,
		index.reports.len(),
		index.newest,
		if stale {
			", a copy older than a day because today's download failed"
		} else {
			""
		},
		now()
	);
	for (at, report) in hits.iter().enumerate() {
		let pdf = crs_pdf(&report.number);
		out.push_str(&format!(
			"{}. {} · {} · {}\n   https://www.everycrsreport.com/reports/{}.html{}\n",
			at + 1,
			report.number,
			report.date,
			report.title,
			report.number,
			if pdf.is_empty() {
				String::new()
			} else {
				format!(" · pdf: {pdf}")
			},
		));
	}
	if by_number.is_none() {
		out.push_str(&format!("{how} · {} shown\n", hits.len()));
	}
	out.push_str("the index's titles were searched, not the reports' texts; CRS itself is at crsreports.congress.gov, which is not read here\n");
	Ok(out)
}

pub struct CrsSearch;

impl Tool for CrsSearch {
	const NAME: &'static str = "crs_search";
	type Error = ToolExecutionError;
	type Args = CrsSearchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Congressional Research Service reports by title, from EveryCRSReport's index of every current report, or one report by its number such as R47639. Titles are searched, not the reports' texts.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["query"],"properties":{
			"query":{"type":"string","description":"Words a report's title must hold, all of them; or a report's number, such as R47639 or IF13067"},
			"limit":{"type":"integer","description":"How many reports, newest first: 1 to 50, 10 by default"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		crs_search_in(&args, &Endpoints::live(), None).await
	}
}

#[cfg(test)]
mod tests {
	use super::super::tests::ask;
	use super::*;
	use crate::loop_v1::tools::http::standin;
	use crate::loop_v1::tools::kept::scratch::Scratch;

	const CRS_TEXT: &str = r#"number,url,sha1,latestPubDate,title,latestPDF,latestHTML
R47639,reports/R47639.json,ab,2026-12-04,"Presidential Medal of Freedom, and other things",files/a.pdf,files/a.html
R48000,reports/R48000.json,cd,2026-11-02,Missile Defense in the Indo-Pacific,files/b.pdf,files/b.html
IF13067,reports/IF13067.json,ef,2026-12-04,Defense Primer: U.S. Southern Command (SOUTHCOM),files/c.pdf,files/c.html
R47500,reports/R47500.json,gh,2025-06-01,China's Missile Defense Debate and Space,files/d.pdf,files/d.html
LSB10336,reports/LSB10336.json,ij,2026-12-03,"The Department's Authority to Expand Expedited Removal",files/e.pdf,files/e.html
"#;

	#[tokio::test]
	async fn crs_reports_are_found_by_title_and_by_number_and_the_index_is_kept() {
		let (base, seen) =
			standin::serve(vec![standin::route("/crs.csv", 200, "text/csv", CRS_TEXT)]);
		let dir = Scratch::new("crs");
		let endpoints = Endpoints {
			everycrs: format!("{base}/crs.csv"),
			..Endpoints::live()
		};
		let found = crs_search_in(&ask("missile defense"), &endpoints, Some(&dir.0))
			.await
			.unwrap();
		for said in [
			"crs_search: \"missile defense\" · EveryCRSReport's index of 5 reports, newest dated 2026-12-04 · asked ",
			"1. R48000 · 2026-11-02 · Missile Defense in the Indo-Pacific\n   https://www.everycrsreport.com/reports/R48000.html · pdf: https://crsreports.congress.gov/product/pdf/R/R48000\n",
			"2. R47500 · 2025-06-01 · China's Missile Defense Debate and Space\n   https://www.everycrsreport.com/reports/R47500.html · pdf: https://crsreports.congress.gov/product/pdf/R/R47500\n",
			"2 title(s) hold every word, newest first · 2 shown\n",
		] {
			assert!(found.contains(said), "missing {said:?} in\n{found}");
		}
		// The index was kept, whole, under the directory given.
		assert_eq!(
			std::fs::read_to_string(dir.0.join("crs.csv")).unwrap(),
			CRS_TEXT
		);
		assert_eq!(seen.lock().unwrap().len(), 1);

		let found = crs_search_in(&ask("if13067"), &endpoints, Some(&dir.0))
			.await
			.unwrap();
		assert!(found.contains("1. IF13067 · 2026-12-04 · Defense Primer: U.S. Southern Command (SOUTHCOM)\n   https://www.everycrsreport.com/reports/IF13067.html · pdf: https://crsreports.congress.gov/product/pdf/IF/IF13067\n"), "{found}");
		// A copy a day old at most is read again, and nothing is asked.
		assert_eq!(seen.lock().unwrap().len(), 1);

		let few = crs_search_in(
			&CrsSearchArgs {
				query: "missile defense".to_string(),
				limit: Some(1),
			},
			&endpoints,
			Some(&dir.0),
		)
		.await
		.unwrap();
		assert!(
			few.contains("2 title(s) hold every word, newest first · 1 shown"),
			"{few}"
		);
		assert!(!few.contains("R47500"), "{few}");
	}

	#[tokio::test]
	async fn a_stale_index_still_answers_and_says_so() {
		let (base, _seen) = standin::serve(vec![standin::route(
			"/crs-down",
			503,
			"text/plain",
			"later",
		)]);
		let dir = Scratch::new("crs-stale");
		dir.kept("crs.csv", CRS_TEXT, 3);
		let found = crs_search_in(
			&ask("missile"),
			&Endpoints {
				everycrs: format!("{base}/crs-down"),
				..Endpoints::live()
			},
			Some(&dir.0),
		)
		.await
		.unwrap();
		assert!(
			found.contains(
				"newest dated 2026-12-04, a copy older than a day because today's download failed"
			),
			"{found}"
		);
		assert!(found.contains("2 title(s) hold every word"), "{found}");
	}
}
