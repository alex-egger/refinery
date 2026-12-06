//! `advisory_lookup`: what NVD and CISA's known-exploited list publish about a vulnerability,
//! by its ID or by words.
//!
//! By ID: the record, the products its configuration names, where it says the affected ranges
//! end, and the references with their tags. By words: the entries of the known-exploited list
//! that hold them, and what NVD published with them in a window, the newest first, each marked
//! when it is on that list. It reports what the sources said. A range that ends before a version
//! is NVD's reading of it; the vendor's advisory says what is fixed.
//!
//! The asking of NVD and the rendering of its records are apart, under this one: `nvd` and
//! `render`.

use std::{
	sync::LazyLock,
	time::{SystemTime, UNIX_EPOCH},
};

use regex::Regex;
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	ioc::{KevEntry, catalog, kev_line},
	osint::cut,
	osint_lookup::Endpoints,
	public_record::{holds_all, words_of},
	xml,
};
use crate::loop_v1::{memory::date_of, memory::now};

mod nvd;
mod render;

#[cfg(test)]
mod tests;

use nvd::{ask, found, stamp};
use render::{brief, described, record};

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
