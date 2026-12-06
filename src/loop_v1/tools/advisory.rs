//! `advisory_lookup`: what NVD and CISA's known-exploited list publish about a vulnerability,
//! by its ID or by words.
//!
//! By ID: the record, the products its configuration names, where it says the affected ranges
//! end, and the references with their tags. By words: the entries of the known-exploited list
//! that hold them, and what NVD published with them in a window, the newest first, each marked
//! when it is on that list. It reports what the sources said. A range that ends before a version
//! is NVD's reading of it; the vendor's advisory says what is fixed.

use std::{
	sync::LazyLock,
	time::{SystemTime, UNIX_EPOCH},
};

use regex::Regex;
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	dates, http,
	ioc::{KevEntry, catalog, cvss, kev_line, nvd},
	osint::cut,
	osint_lookup::{Endpoints, under},
	public_record::{holds_all, words_of},
	xml,
};
use crate::loop_v1::{memory::date_of, memory::now};

/// How far back a search of NVD looks unless asked.
const DEFAULT_DAYS: u32 = 90;
/// The longest window NVD takes for a publication date: it refuses a longer one.
const LONGEST_WINDOW: u32 = 120;
/// The most entries one search shows unless asked.
const DEFAULT_SHOWN: usize = 10;
/// The most one search shows.
const MAX_SHOWN: usize = 50;
/// The most characters a keyword holds.
const KEYWORD_CHARS: usize = 128;

#[derive(Debug, Clone, Deserialize)]
pub struct AdvisoryLookupArgs {
	/// A CVE ID, such as `CVE-2024-3094`.
	#[serde(default)]
	pub id: Option<String>,
	/// Words to look for, when no ID is given.
	#[serde(default)]
	pub keyword: Option<String>,
	/// `both` unless asked, `nvd` for NVD alone, or `kev` for the known-exploited list alone.
	#[serde(default)]
	pub source: Option<String>,
	/// For words: how far back NVD is asked, in days. 90 unless asked, 120 at most.
	#[serde(default)]
	pub days: Option<u32>,
	/// For words: the most entries to show. 10 unless asked, 50 at most.
	#[serde(default)]
	pub limit: Option<usize>,
}

pub struct AdvisoryLookup;

impl Tool for AdvisoryLookup {
	const NAME: &'static str = "advisory_lookup";
	type Error = ToolExecutionError;
	type Args = AdvisoryLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"What NVD and CISA's known-exploited list publish about a vulnerability. By CVE ID: whether it is known to be exploited and since when, the score, the products its configuration names, where the affected ranges end, and the references with their tags. By words: the known-exploited entries that hold them, and what NVD published with them in the last 90 days, the newest first."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"id":{"type":"string","description":"A CVE ID, such as CVE-2024-3094"},
			"keyword":{"type":"string","description":"Words to look for, when no ID is given: a product, a vendor"},
			"source":{"type":"string","enum":["both","nvd","kev"],"description":"both unless asked"},
			"days":{"type":"integer","description":"For words, how far back NVD is asked; 90 unless asked, 120 at most"},
			"limit":{"type":"integer","description":"For words, the most entries to show; 10 unless asked, 50 at most"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		advisory_lookup_in(&args, &Endpoints::live(), unix_now()).await
	}
}

/// Which sources are asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
	Both,
	Nvd,
	Kev,
}

impl Source {
	fn parse(word: Option<&str>) -> Result<Self, ToolExecutionError> {
		match word.map(str::trim) {
			None | Some("") | Some("both") => Ok(Self::Both),
			Some("nvd") => Ok(Self::Nvd),
			Some("kev") => Ok(Self::Kev),
			Some(other) => Err(ToolExecutionError::other(format!(
				"`{other}` is not a source: both, nvd or kev"
			))),
		}
	}

	fn nvd(self) -> bool {
		self != Self::Kev
	}

	fn kev(self) -> bool {
		self != Self::Nvd
	}

	fn named(self) -> &'static str {
		match self {
			Self::Both => "NVD and CISA's known-exploited list",
			Self::Nvd => "NVD",
			Self::Kev => "CISA's known-exploited list",
		}
	}
}

fn unix_now() -> i64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|passed| passed.as_secs() as i64)
		.unwrap_or(0)
}

/// NVD's own form of a moment: `2026-12-05T00:00:00.000`.
fn stamp(unix: i64) -> String {
	format!("{}.000", dates::stamp(unix).trim_end_matches('Z'))
}

// ---------------------------------------------------------------------------------------
// NVD
// ---------------------------------------------------------------------------------------

/// One ask of NVD, with the pause it wants between two requests. A source that is limiting says
/// so, and nothing else about it is guessed.
async fn ask(
	endpoints: &Endpoints,
	pairs: &[(&str, &str)],
) -> Result<Value, ToolExecutionError> {
	let mut url = under(&endpoints.nvd, "")?;
	url.query_pairs_mut().extend_pairs(pairs.iter().copied());
	let answer = nvd(&url).await?;
	// NVD says a rate limit with a 429 or a 403, and names it in its body.
	let body = String::from_utf8_lossy(&answer.body).to_ascii_lowercase();
	let limiting = answer.status == 429 || (answer.status == 403 && body.contains("rate"));
	if limiting {
		return Err(ToolExecutionError::other(
			"NVD is limiting this address: without a key it allows five requests in thirty \
			 seconds. Wait a while and ask again",
		));
	}
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	http::json(&answer)
}

/// The page to ask for when a list is longer than what is shown: NVD lists the oldest first and
/// takes no sort, so the newest are at its end.
fn last_page(total: u64, shown: usize) -> Option<u64> {
	(total > shown as u64).then(|| total - shown as u64)
}

/// What NVD published with `keyword` between two moments, the newest first, and how many it
/// counts. One request when the list is short enough to come whole; two when it is not.
async fn found(
	endpoints: &Endpoints,
	keyword: &str,
	from: i64,
	to: i64,
	shown: usize,
) -> Result<(u64, Vec<Value>), ToolExecutionError> {
	let (start, end, size) = (stamp(from), stamp(to), shown.to_string());
	let mut pairs = vec![
		("keywordSearch", keyword),
		("pubStartDate", start.as_str()),
		("pubEndDate", end.as_str()),
		("resultsPerPage", size.as_str()),
	];
	let first = ask(endpoints, &pairs).await?;
	let total = first["totalResults"].as_u64().unwrap_or(0);
	let mut listed = first["vulnerabilities"]
		.as_array()
		.cloned()
		.unwrap_or_default();
	if let Some(last) = last_page(total, shown) {
		let last = last.to_string();
		pairs.push(("startIndex", last.as_str()));
		listed = ask(endpoints, &pairs).await?["vulnerabilities"]
			.as_array()
			.cloned()
			.unwrap_or_default();
	}
	let mut cves: Vec<Value> = listed.into_iter().map(|item| item["cve"].clone()).collect();
	newest_first(&mut cves);
	cves.truncate(shown);
	Ok((total, cves))
}

fn published(cve: &Value) -> &str {
	cve["published"].as_str().unwrap_or("")
}

/// The records NVD listed, the most recently published first.
fn newest_first(cves: &mut [Value]) {
	cves.sort_by(|a, b| published(b).cmp(published(a)));
}

/// The English description's first line, on one line.
fn described(cve: &Value, max: usize) -> String {
	let description = cve["descriptions"]
		.as_array()
		.into_iter()
		.flatten()
		.find(|description| description["lang"] == "en")
		.and_then(|description| description["value"].as_str())
		.unwrap_or("");
	let first = description
		.lines()
		.find(|line| !line.trim().is_empty())
		.unwrap_or("");
	xml::one_line(&[cut(first, max)])
}

/// One line on a record: its ID, when it was published, its status and its score.
fn brief(cve: &Value) -> String {
	format!(
		"{} · published {} · status {}{}",
		cve["id"].as_str().unwrap_or(""),
		date_of(published(cve)).unwrap_or_default(),
		cve["vulnStatus"].as_str().unwrap_or(""),
		cvss(cve)
	)
}

/// The weaknesses a record names.
fn weaknesses(cve: &Value) -> Vec<&str> {
	cve["weaknesses"]
		.as_array()
		.into_iter()
		.flatten()
		.flat_map(|kind| kind["description"].as_array().into_iter().flatten())
		.filter_map(|description| description["value"].as_str())
		.take(4)
		.collect()
}

/// The vendor and the product in a CPE name.
fn cpe(criteria: &str) -> Option<(&str, &str)> {
	let parts: Vec<&str> = criteria.split(':').collect();
	(parts.first() == Some(&"cpe") && parts.len() >= 6).then(|| (parts[3], parts[4]))
}

/// The versions a match in NVD's configuration names: a range when it gives one.
fn span(matched: &Value) -> String {
	let text = |key: &str| matched[key].as_str().filter(|value| !value.is_empty());
	let version = || {
		matched["criteria"]
			.as_str()
			.and_then(|criteria| criteria.split(':').nth(5))
			.filter(|version| *version != "*" && !version.is_empty())
			.unwrap_or("any version")
	};
	match (
		text("versionStartIncluding"),
		text("versionEndExcluding"),
		text("versionEndIncluding"),
	) {
		(Some(start), Some(end), _) => format!("{start} to before {end}"),
		(Some(start), _, Some(end)) => format!("{start} to {end}"),
		(Some(start), None, None) => format!("from {start}"),
		(None, Some(end), _) => format!("before {end}"),
		(None, None, Some(end)) => format!("up to {end}"),
		_ => version().to_string(),
	}
}

/// The most products one record names.
const MAX_PRODUCTS: usize = 12;
/// The most versions a record's ranges are said to end before.
const MAX_ENDS: usize = 8;
/// The most references one record shows.
const MAX_REFERENCES: usize = 10;

/// The products NVD's configuration names as affected, each once with the versions it gives,
/// and the versions its ranges end before.
fn products(cve: &Value) -> (Vec<String>, Vec<String>) {
	let (mut lines, mut ends): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
	for node in cve["configurations"]
		.as_array()
		.into_iter()
		.flatten()
		.flat_map(|configuration| configuration["nodes"].as_array().into_iter().flatten())
	{
		for matched in node["cpeMatch"].as_array().into_iter().flatten() {
			if matched["vulnerable"] != true {
				continue;
			}
			let Some((vendor, product)) = cpe(matched["criteria"].as_str().unwrap_or(""))
			else {
				continue;
			};
			let line = format!("{vendor} {product} · {}", span(matched));
			if lines.len() < MAX_PRODUCTS && !lines.contains(&line) {
				lines.push(line);
			}
			if let Some(end) = matched["versionEndExcluding"]
				.as_str()
				.filter(|end| !end.is_empty())
				&& ends.len() < MAX_ENDS
				&& !ends.iter().any(|held| held == end)
			{
				ends.push(end.to_string());
			}
		}
	}
	(lines, ends)
}

/// The tags that say a reference is one to read first.
const FIRST: [&str; 5] = [
	"Vendor Advisory",
	"Patch",
	"US Government Resource",
	"Mitigation",
	"Exploit",
];

/// A record's references, each URL once, the ones to read first at the top and in NVD's own
/// order within a rank, each with its tags. Several sources submit the same address.
fn references(cve: &Value) -> Vec<String> {
	let mut ranked: Vec<(usize, &str, String)> = Vec::new();
	for reference in cve["references"].as_array().into_iter().flatten() {
		let Some(url) = reference["url"].as_str() else {
			continue;
		};
		if ranked.iter().any(|(_, seen, _)| *seen == url) {
			continue;
		}
		let tags: Vec<&str> = reference["tags"]
			.as_array()
			.into_iter()
			.flatten()
			.filter_map(Value::as_str)
			.collect();
		let rank = FIRST
			.iter()
			.position(|first| tags.contains(first))
			.unwrap_or(FIRST.len());
		let line = if tags.is_empty() {
			url.to_string()
		} else {
			format!("{}: {url}", tags.join(", "))
		};
		ranked.push((rank, url, line));
	}
	ranked.sort_by_key(|(rank, _, _)| *rank);
	ranked.into_iter().map(|(_, _, line)| line).collect()
}

/// A record as NVD keeps it, in full.
fn record(cve: &Value) -> String {
	let text = |key: &str| cve[key].as_str().unwrap_or("").trim().to_string();
	let mut out = format!(
		"NVD: published {} · last modified {} · status {}",
		date_of(&text("published")).unwrap_or_default(),
		date_of(&text("lastModified")).unwrap_or_default(),
		text("vulnStatus")
	);
	out.push_str(&cvss(cve));
	let weaknesses = weaknesses(cve);
	if !weaknesses.is_empty() {
		out.push_str(&format!(" · {}", weaknesses.join(", ")));
	}
	out.push('\n');
	out.push_str(&format!("  {}\n", described(cve, 600)));
	let (lines, ends) = products(cve);
	if !lines.is_empty() {
		out.push_str("  products NVD's configuration names:\n");
		for line in &lines {
			out.push_str(&format!("    {line}\n"));
		}
	}
	out.push_str(&format!(
		"  the ranges end before: {}\n",
		if ends.is_empty() {
			"no version is named".to_string()
		} else {
			ends.join(", ")
		}
	));
	let references = references(cve);
	if !references.is_empty() {
		out.push_str(&format!(
			"  references ({}), the ones to read first at the top:\n",
			references.len()
		));
		for line in references.iter().take(MAX_REFERENCES) {
			out.push_str(&format!("    {line}\n"));
		}
	}
	out
}

// ---------------------------------------------------------------------------------------
// The tool
// ---------------------------------------------------------------------------------------

/// A CVE ID as NVD writes it, or why it is not one.
fn cve_id(raw: &str) -> Result<String, ToolExecutionError> {
	static CVE: LazyLock<Regex> =
		LazyLock::new(|| Regex::new(r"(?i)^cve-\d{4}-\d{4,7}$").unwrap());
	let id = raw.trim().to_ascii_uppercase();
	if CVE.is_match(&id) {
		Ok(id)
	} else {
		Err(ToolExecutionError::other(format!(
			"`{raw}` is not a CVE ID, such as CVE-2024-3094"
		)))
	}
}

/// Words for NVD: no wildcards and no quotes, which it reads as its own syntax.
fn checked(keyword: &str) -> Result<String, ToolExecutionError> {
	let keyword = keyword.trim();
	if keyword.is_empty() || keyword.chars().count() > KEYWORD_CHARS {
		return Err(ToolExecutionError::other(format!(
			"a keyword is 1..={KEYWORD_CHARS} characters"
		)));
	}
	if keyword.contains(['*', '"', '\'', '\\', '<', '>', ';', '&', '|']) {
		return Err(ToolExecutionError::other(
			"a keyword is words: NVD reads a wildcard or a quote as its own search syntax",
		));
	}
	Ok(keyword.to_string())
}

/// How many days NVD is asked over.
fn days(asked: Option<u32>) -> Result<u32, ToolExecutionError> {
	match asked {
		None => Ok(DEFAULT_DAYS),
		Some(days) if (1..=LONGEST_WINDOW).contains(&days) => Ok(days),
		Some(days) => Err(ToolExecutionError::other(format!(
			"days must be 1..={LONGEST_WINDOW}: NVD refuses a longer window, not {days}"
		))),
	}
}

/// How many entries one search shows.
fn shown(asked: Option<usize>) -> Result<usize, ToolExecutionError> {
	match asked {
		None => Ok(DEFAULT_SHOWN),
		Some(shown) if (1..=MAX_SHOWN).contains(&shown) => Ok(shown),
		Some(shown) => Err(ToolExecutionError::other(format!(
			"limit must be 1..={MAX_SHOWN}, not {shown}"
		))),
	}
}

/// The answer, or why no source could give one: a source that failed is named at the end, and
/// the footer is added once something answered.
fn finish(
	mut out: String,
	failed: Vec<String>,
	footer: &str,
) -> Result<String, ToolExecutionError> {
	// An answer is more than its first line.
	if out.lines().count() < 2 {
		return Err(ToolExecutionError::other(format!(
			"no source answered: {}",
			failed.join("; ")
		)));
	}
	for line in &failed {
		out.push_str(line);
		out.push('\n');
	}
	out.push_str(footer);
	Ok(out)
}

/// One vulnerability by its ID.
async fn by_id(
	id: &str,
	source: Source,
	endpoints: &Endpoints,
) -> Result<String, ToolExecutionError> {
	let mut out = format!(
		"advisory_lookup: {id} · asked {} · {}\n",
		now(),
		source.named()
	);
	let mut failed = Vec::new();
	if source.kev() {
		match catalog(endpoints).await {
			Ok(kev) => {
				out.push_str(&kev_line(id, &kev));
				out.push('\n');
			}
			Err(error) => failed.push(format!(
				"CISA's known-exploited list could not be read: {error}"
			)),
		}
	}
	if source.nvd() {
		match ask(endpoints, &[("cveId", id)]).await {
			Ok(answer) => {
				let cve = answer["vulnerabilities"]
					.as_array()
					.and_then(|items| items.first())
					.map(|item| &item["cve"]);
				match cve {
					Some(cve) => out.push_str(&record(cve)),
					None => out.push_str("NVD: no record of this ID\n"),
				}
			}
			Err(error) => failed.push(format!("NVD could not be read: {error}")),
		}
	}
	finish(
		out,
		failed,
		"a range that ends before a version is NVD's reading of the configuration; the vendor's \
		 advisory, among the references, says what is fixed\n",
	)
}

/// What the sources publish about a product or a vendor, by words.
async fn by_keyword(
	keyword: &str,
	source: Source,
	days: u32,
	shown: usize,
	endpoints: &Endpoints,
	now_unix: i64,
) -> Result<String, ToolExecutionError> {
	let from = now_unix - i64::from(days) * 86_400;
	let mut out = format!(
		"advisory_lookup: {keyword:?} · NVD asked for what it published since {} ({days} days) · asked {} · {}\n",
		date_of(&stamp(from)).unwrap_or_default(),
		now(),
		source.named()
	);
	let words = words_of(keyword);
	let mut failed = Vec::new();
	let list = if source.kev() {
		Some(catalog(endpoints).await)
	} else {
		None
	};
	let kev = match list {
		Some(Ok(kev)) => Some(kev),
		Some(Err(error)) => {
			failed.push(format!(
				"CISA's known-exploited list could not be read: {error}"
			));
			None
		}
		None => None,
	};
	if let Some(kev) = &kev {
		let hits: Vec<&KevEntry> = kev
			.vulnerabilities
			.iter()
			.filter(|entry| {
				holds_all(
					&format!("{} {} {}", entry.vendor, entry.product, entry.name),
					&words,
				)
			})
			.collect();
		out.push_str(&format!(
			"CISA's known-exploited list: {} of its {} entries hold every word, whatever their date{}\n",
			if hits.is_empty() {
				"none".to_string()
			} else {
				hits.len().to_string()
			},
			kev.vulnerabilities.len(),
			if source.nvd() {
				"; * below is on it"
			} else {
				""
			}
		));
		for (at, entry) in hits.iter().take(shown).enumerate() {
			out.push_str(&format!(
				"{}. {} · {} {} · added {} · federal action due {} · ransomware use: {}\n",
				at + 1,
				entry.cve,
				entry.vendor,
				entry.product,
				date_of(&entry.added).unwrap_or_default(),
				date_of(&entry.due).unwrap_or_default(),
				if entry.ransomware.is_empty() {
					"not stated".to_string()
				} else {
					entry.ransomware.clone()
				}
			));
			out.push_str(&format!("   {}\n", xml::one_line(&[cut(&entry.name, 160)])));
		}
	}
	if source.nvd() {
		match found(endpoints, keyword, from, now_unix, shown).await {
			Ok((total, cves)) => {
				let more = if cves.len() < total as usize {
					format!(", the {} most recent shown", cves.len())
				} else {
					String::new()
				};
				out.push_str(&format!(
					"NVD: {} published with every word in the window{more}{}\n",
					if total == 0 {
						"nothing".to_string()
					} else {
						total.to_string()
					},
					if kev.is_some() {
						"; * is on the known-exploited list"
					} else {
						""
					}
				));
				for (at, cve) in cves.iter().enumerate() {
					let on = kev.as_ref().is_some_and(|kev| {
						kev.vulnerabilities
							.iter()
							.any(|entry| entry.cve == cve["id"].as_str().unwrap_or(""))
					});
					out.push_str(&format!(
						"{}. {}{}\n",
						at + 1,
						if on { "* " } else { "" },
						brief(cve)
					));
					out.push_str(&format!("   {}\n", described(cve, 240)));
				}
			}
			Err(error) => failed.push(format!("NVD could not be read: {error}")),
		}
	}
	finish(
		out,
		failed,
		"a list that does not name a vulnerability is no finding that it is safe; an ID answers in \
		 full: advisory_lookup(id = \"CVE-…\")\n",
	)
}

/// The tool's answer for given sources, so a test can give its own.
pub(crate) async fn advisory_lookup_in(
	args: &AdvisoryLookupArgs,
	endpoints: &Endpoints,
	now_unix: i64,
) -> Result<String, ToolExecutionError> {
	let source = Source::parse(args.source.as_deref())?;
	let id = args
		.id
		.as_deref()
		.map(str::trim)
		.filter(|id| !id.is_empty());
	let keyword = args
		.keyword
		.as_deref()
		.map(str::trim)
		.filter(|keyword| !keyword.is_empty());
	match (id, keyword) {
		(Some(_), Some(_)) => Err(ToolExecutionError::other(
			"give `id` or `keyword`, not both",
		)),
		(Some(id), None) => by_id(&cve_id(id)?, source, endpoints).await,
		(None, Some(keyword)) => {
			by_keyword(
				&checked(keyword)?,
				source,
				days(args.days)?,
				shown(args.limit)?,
				endpoints,
				now_unix,
			)
			.await
		}
		(None, None) => Err(ToolExecutionError::other(
			"give a CVE ID in `id`, or words in `keyword`",
		)),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::http::standin;

	const RECORD: &str = r#"{"resultsPerPage":1,"startIndex":0,"totalResults":1,"format":"NVD_CVE","version":"2.0","vulnerabilities":[{"cve":{
"id":"CVE-2024-3094","sourceIdentifier":"secalert@redhat.com","published":"2024-03-29T17:15:22.000","lastModified":"2025-11-01T00:00:00.000","vulnStatus":"Modified","cveTags":[],
"descriptions":[{"lang":"en","value":"XZ Utils prior to 5.6.1 contain a backdoor.\n\nA second paragraph, not shown by a first line."}],
"metrics":{"cvssMetricV31":[{"type":"Primary","source":"security@openvpn.org","cvssData":{"version":"3.1","vectorString":"CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H","baseScore":10.0,"baseSeverity":"CRITICAL"}}]},
"weaknesses":[{"description":[{"lang":"en","value":"CWE-502"}]}],
"configurations":[{"nodes":[{"operator":"OR","negate":false,"cpeMatch":[
{"vulnerable":true,"criteria":"cpe:2.3:a:tukaani:xz:5.6.0:*:*:*:*:*:*:*","matchCriteriaId":"X"},
{"vulnerable":true,"criteria":"cpe:2.3:a:tukaani:xz:5.6.1:*:*:*:*:*:*:*","matchCriteriaId":"X2"},
{"vulnerable":true,"criteria":"cpe:2.3:a:fortinet:fortios:7.4.3:*:*:*:*:*:*:*","versionStartIncluding":"7.0.0","versionEndExcluding":"7.4.7","matchCriteriaId":"Y"},
{"vulnerable":false,"criteria":"cpe:2.3:o:redhat:enterprise_linux:10:*:*:*:*:*:*:*","matchCriteriaId":"Z"}]}]}],
"references":[
{"url":"https://access.redhat.com/security/cve/CVE-2024-3094","source":"secalert@redhat.com","tags":["Third Party Advisory"]},
{"url":"https://github.com/tukaani-project/xz/commit/1feda5f0","source":"x","tags":["Patch"]},
{"url":"https://nvd.nist.gov/vuln/detail","source":"x"},
{"url":"https://github.com/tukaani-project/xz/commit/1feda5f0","source":"another@cve.example","tags":["Patch"]},
{"url":"https://www.cisa.gov/news-events/cisa-bulletins/sb24-100","source":"x","tags":["US Government Resource"]}
]}}]}"#;

	const CATALOG: &str = r#"{"title":"CISA Catalog of Known Exploited Vulnerabilities","catalogVersion":"1.0.0","dateReleased":"2026-12-05T00:00:00.000","count":2,"vulnerabilities":[
{"cveID":"CVE-2024-55591","vendorProject":"Fortinet","product":"FortiOS","vulnerabilityName":"Fortinet FortiOS Authentication Bypass Using Alternate Path or Channel","dateAdded":"2025-01-14","dueDate":"2025-02-04","knownRansomwareCampaignUse":"Known","notes":"https://www.cisa.gov/known-exploited-vulnerabilities-catalog"},
{"cveID":"CVE-2024-3094","vendorProject":"Tukaani","product":"XZ","vulnerabilityName":"XZ Tools Malicious Code","dateAdded":"2024-03-29","dueDate":"2024-04-22","knownRansomwareCampaignUse":"Unknown","notes":"https://www.cisa.gov/known-exploited-vulnerabilities-catalog"}]}"#;

	fn endpoints(base: &str) -> Endpoints {
		Endpoints {
			nvd: format!("{base}/nvd"),
			kev: format!("{base}/kev"),
			..Endpoints::live()
		}
	}

	fn sources(nvd: standin::Route, kev: Option<standin::Route>) -> Endpoints {
		let mut routes = vec![nvd];
		routes.extend(kev);
		let (base, _seen) = standin::serve(routes);
		endpoints(&base)
	}

	fn ask(
		id: Option<&str>,
		keyword: Option<&str>,
		source: Option<&str>,
		days: Option<u32>,
	) -> AdvisoryLookupArgs {
		AdvisoryLookupArgs {
			id: id.map(str::to_string),
			keyword: keyword.map(str::to_string),
			source: source.map(str::to_string),
			days,
			limit: None,
		}
	}

	#[tokio::test]
	async fn an_id_reads_the_catalog_and_the_record() {
		let endpoints = sources(
			standin::route("/nvd", 200, "application/json", RECORD),
			Some(standin::route("/kev", 200, "application/json", CATALOG)),
		);
		let out = advisory_lookup_in(
			&ask(Some(" cve-2024-3094 "), None, None, None),
			&endpoints,
			1_767_657_600,
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.starts_with("advisory_lookup: CVE-2024-3094 · asked ")
				&& out.contains(" · NVD and CISA's known-exploited list\n"),
			"{out}"
		);
		assert!(
			out.contains(
				"known exploited: yes · on CISA's known-exploited list since 2024-03-29 · federal \
				 action due 2024-04-22 · ransomware use: Unknown · Tukaani XZ: XZ Tools Malicious Code\n"
			),
			"{out}"
		);
		assert!(
			out.contains(
				"NVD: published 2024-03-29 · last modified 2025-11-01 · status Modified · CVSS 3.1 \
				 10.0 CRITICAL · CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H · CWE-502\n  XZ Utils \
				 prior to 5.6.1 contain a backdoor.\n"
			),
			"{out}"
		);
		assert!(
			out.contains(
				"  products NVD's configuration names:\n    tukaani xz · 5.6.0\n    tukaani xz · \
				 5.6.1\n    fortinet fortios · 7.0.0 to before 7.4.7\n  the ranges end before: 7.4.7\n"
			),
			"{out}"
		);
		// The patch and the government's notice come before a third party's, in NVD's own order
		// within a rank; one with no tag comes last.
		let patch = out
			.find("    Patch: https://github.com")
			.expect("the patch");
		let bulletin = out
			.find("    US Government Resource:")
			.expect("the bulletin");
		let third = out
			.find("    Third Party Advisory:")
			.expect("the third party");
		let plain = out
			.find("    https://nvd.nist.gov/vuln/detail")
			.expect("the plain");
		assert!(patch < third && bulletin < third && third < plain, "{out}");
		// Two sources gave the patch's address: it is shown once.
		assert_eq!(
			out.matches("https://github.com/tukaani-project/xz/commit/1feda5f0")
				.count(),
			1,
			"{out}"
		);
	}

	#[tokio::test]
	async fn words_read_the_catalog_and_the_newest_of_nvd() {
		let endpoints = sources(
			standin::route("/nvd", 200, "application/json", RECORD),
			Some(standin::route("/kev", 200, "application/json", CATALOG)),
		);
		let args = AdvisoryLookupArgs {
			days: Some(30),
			limit: Some(3),
			..ask(None, Some("fortios"), None, None)
		};
		let out = advisory_lookup_in(&args, &endpoints, 1_767_657_600)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		// 1_767_657_600 is 2026-01-06T00:00:00Z; thirty days before is 2025-12-07.
		assert!(
			out.starts_with(
				"advisory_lookup: \"fortios\" · NVD asked for what it published since 2025-12-07 (30 \
				 days) · asked "
			),
			"{out}"
		);
		assert!(
			out.contains(
				"CISA's known-exploited list: 1 of its 2 entries hold every word, whatever their date; * \
				 below is on it\n"
			),
			"{out}"
		);
		assert!(
			out.contains(
				"1. CVE-2024-55591 · Fortinet FortiOS · added 2025-01-14 · federal action due \
				 2025-02-04 · ransomware use: Known\n   Fortinet FortiOS Authentication Bypass Using \
				 Alternate Path or Channel\n"
			),
			"{out}"
		);
		// The record is on the catalog, so it is marked.
		assert!(
			out.contains("NVD: 1 published with every word in the window; * is on the known-exploited list\n1. * CVE-2024-3094 · published 2024-03-29 · status Modified · CVSS 3.1"),
			"{out}"
		);
	}

	#[tokio::test]
	async fn a_source_alone_answers_alone_and_a_failure_is_named() {
		let endpoints = sources(
			standin::route(
				"/nvd",
				403,
				"application/json",
				"{\"error\":\"RATE_LIMIT\"}",
			),
			Some(standin::route("/kev", 500, "text/plain", "later")),
		);
		let said =
			advisory_lookup_in(&ask(Some("CVE-2024-3094"), None, None, None), &endpoints, 0)
				.await
				.expect_err("nothing answered");
		let said = said.to_string();
		assert!(
			said.contains("CISA's known-exploited list could not be read: "),
			"{said}"
		);
		assert!(said.contains("NVD is limiting this address"), "{said}");
		// NVD alone, when it is limiting.
		let said = advisory_lookup_in(
			&ask(Some("CVE-2024-3094"), None, Some("nvd"), None),
			&endpoints,
			0,
		)
		.await
		.expect_err("limited");
		assert!(
			said.to_string()
				.contains("NVD is limiting this address: without a key"),
			"{said}"
		);
		// The catalog alone answers with its own line and no record.
		let endpoints = sources(
			standin::route("/nvd", 500, "text/plain", "later"),
			Some(standin::route("/kev", 200, "application/json", CATALOG)),
		);
		let out = advisory_lookup_in(
			&ask(Some("CVE-2024-9999"), None, Some("kev"), None),
			&endpoints,
			0,
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.contains(
				"known exploited: not on CISA's known-exploited list (catalog 1.0.0, 2 entries)"
			),
			"{out}"
		);
		assert!(!out.contains("NVD:"), "{out}");
	}

	#[tokio::test]
	async fn what_cannot_be_asked_says_what_to_give() {
		let endpoints = &sources(standin::route("/nvd", 500, "text/plain", "later"), None);
		let said = |args: AdvisoryLookupArgs| async move {
			advisory_lookup_in(&args, endpoints, 0)
				.await
				.expect_err("refused")
				.to_string()
		};
		let both = ask(Some("CVE-2024-3094"), Some("xz"), None, None);
		assert!(
			said(both)
				.await
				.contains("give `id` or `keyword`, not both")
		);
		let none = ask(None, None, None, None);
		assert!(
			said(none)
				.await
				.contains("give a CVE ID in `id`, or words in `keyword`")
		);
		let id = ask(Some("CVE-2024-30"), None, None, None);
		assert!(said(id).await.contains("`CVE-2024-30` is not a CVE ID"));
		let keyword = ask(None, Some("for*"), None, None);
		assert!(
			said(keyword)
				.await
				.contains("NVD reads a wildcard or a quote")
		);
		let source = ask(Some("CVE-2024-3094"), None, Some("mitre"), None);
		assert!(
			said(source)
				.await
				.contains("`mitre` is not a source: both, nvd or kev")
		);
		let days = ask(None, Some("xz"), None, Some(121));
		assert!(
			said(days)
				.await
				.contains("days must be 1..=120: NVD refuses a longer window, not 121")
		);
		let limit = AdvisoryLookupArgs {
			limit: Some(51),
			..ask(None, Some("xz"), None, None)
		};
		assert!(said(limit).await.contains("limit must be 1..=50, not 51"));
	}

	#[test]
	fn a_long_list_is_asked_for_its_last_page_and_shown_newest_first() {
		assert_eq!(last_page(10, 10), None);
		assert_eq!(last_page(3, 10), None);
		assert_eq!(last_page(45, 10), Some(35));
		let mut cves = vec![
			json!({"id": "A", "published": "2026-09-08T00:00:00.000"}),
			json!({"id": "C", "published": "2026-11-10T00:00:00.000"}),
			json!({"id": "B", "published": "2026-10-13T00:00:00.000"}),
		];
		newest_first(&mut cves);
		let ids: Vec<&str> = cves.iter().map(|cve| cve["id"].as_str().unwrap()).collect();
		assert_eq!(ids, ["C", "B", "A"]);
		assert_eq!(
			cpe("cpe:2.3:a:tukaani:xz:5.6.0:*:*:*:*:*:*:*"),
			Some(("tukaani", "xz"))
		);
		assert_eq!(cpe("not a cpe"), None);
	}

	#[test]
	fn a_match_is_read_as_the_range_it_gives() {
		let range = json!({"criteria":"cpe:2.3:a:fortinet:fortios:7.4.3:*:*:*:*:*:*:*","versionStartIncluding":"7.0.0","versionEndExcluding":"7.4.7"});
		assert_eq!(span(&range), "7.0.0 to before 7.4.7");
		let end = json!({"criteria":"cpe:2.3:a:fortinet:fortios:7.4.3:*:*:*:*:*:*:*","versionEndIncluding":"7.4.7"});
		assert_eq!(span(&end), "up to 7.4.7");
		let one = json!({"criteria":"cpe:2.3:a:tukaani:xz:5.6.0:*:*:*:*:*:*:*"});
		assert_eq!(span(&one), "5.6.0");
		let any = json!({"criteria":"cpe:2.3:a:tukaani:xz:*:*:*:*:*:*:*"});
		assert_eq!(span(&any), "any version");
	}

	#[ignore = "makes real network requests"]
	#[tokio::test]
	async fn live_advisory_lookup() {
		for args in [
			ask(Some("CVE-2024-3094"), None, None, None),
			ask(None, Some("fortios"), None, Some(90)),
		] {
			let out = advisory_lookup_in(&args, &Endpoints::live(), unix_now())
				.await
				.unwrap_or_else(|error| panic!("{error}"));
			println!("{out}");
		}
	}
}
