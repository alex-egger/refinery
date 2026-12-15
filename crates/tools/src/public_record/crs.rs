//! `crs_search`: the Congressional Research Service's reports, by title or by number, through
//! EveryCRSReport's index of every current report.

use refinery_base::Error;
use refinery_base::error::Context as _;
use refinery_base::tool_impl;
use std::path::Path;

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;

use super::{Endpoints, PATIENCE, holds_all, limit_of, words_of};
use crate::kept::{Kept, Spec, cache_dir};
use refinery_memory::now;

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
fn crs(text: &str) -> Result<Index, Error> {
	let mut reader = csv::ReaderBuilder::new()
		.has_headers(true)
		.flexible(true)
		.from_reader(text.as_bytes());
	let mut reports = Vec::new();
	for record in reader.records() {
		let record = record.context("the index's CSV could not be read")?;
		let cell = |at: usize| record.get(at).unwrap_or_default().trim().to_string();
		reports.push(Report {
			number: cell(0),
			date: cell(3),
			title: cell(4),
		});
	}
	if reports.is_empty() {
		return Err("the index holds no report".into());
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

tool_impl! {
	CrsSearch {
		name: "crs_search",
		args: CrsSearchArgs,
		description: "Congressional Research Service reports by title, from EveryCRSReport's index of every current report, or one report by its number such as R47639. Titles are searched, not the reports' texts.",
		parameters: json!({"type":"object","required":["query"],"properties":{
					"query":{"type":"string","description":"Words a report's title must hold, all of them; or a report's number, such as R47639 or IF13067"},
					"limit":{"type":"integer","description":"How many reports, newest first: 1 to 50, 10 by default"}
				}}),
		call: args => crs_search_in(&args, &Endpoints::live(), None).await,
	}
}

#[cfg(test)]
mod tests;
