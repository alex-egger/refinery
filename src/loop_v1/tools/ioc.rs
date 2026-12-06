//! `ioc_extract` and `ioc_check`: the indicators a text names, and what the public sources
//! publish about one.
//!
//! `ioc_extract` reads a text or a workspace file and asks nothing of the network. `ioc_check`
//! asks the sources that publish what they know of an indicator, and says which of them
//! answered. None of them is asked whether anything is safe.

use std::{
	net::{IpAddr, Ipv4Addr},
	sync::LazyLock,
	time::{Duration, Instant},
};

use futures::future;
use regex::Regex;
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;
use url::Url;

use super::{
	dates, http,
	osint::cut,
	osint_lookup::{Endpoints, internetdb, under},
	workspace::resolve_workspace_path,
	xml,
};
use crate::loop_v1::{dotenv::Keys, keys::keys, memory::date_of, memory::now};

/// The most text one call reads.
const MAX_TEXT_BYTES: u64 = 4 * 1024 * 1024;
/// How long the known-exploited list is held for, in this process.
const KEV_FRESH: Duration = Duration::from_secs(86_400);
/// What NVD asks of a caller without a key: this long between two requests.
const NVD_PAUSE: Duration = Duration::from_millis(600);

// ---------------------------------------------------------------------------------------
// What an indicator is
// ---------------------------------------------------------------------------------------

/// What an indicator is, by its shape.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Indicator {
	Cve(String),
	Ip(IpAddr),
	Domain(String),
	/// An MD5, a SHA-1 or a SHA-256, by its kind and its digits.
	Hash(&'static str, String),
}

impl Indicator {
	fn kind(&self) -> &'static str {
		match self {
			Self::Cve(_) => "CVE",
			Self::Ip(_) => "IP address",
			Self::Domain(_) => "domain",
			Self::Hash(kind, _) => kind,
		}
	}

	fn shown(&self) -> String {
		match self {
			Self::Cve(id) => id.clone(),
			Self::Ip(ip) => ip.to_string(),
			Self::Domain(domain) => domain.clone(),
			Self::Hash(_, hash) => hash.clone(),
		}
	}
}

/// The kind of a hash by the number of its characters, when every one is a hexadecimal digit.
fn hash_of(raw: &str) -> Option<(&'static str, String)> {
	if !raw.bytes().all(|byte| byte.is_ascii_hexdigit()) {
		return None;
	}
	let kind = match raw.len() {
		32 => "md5",
		40 => "sha1",
		64 => "sha256",
		_ => return None,
	};
	Some((kind, raw.to_ascii_lowercase()))
}

/// One indicator by its shape. `Err` says what would be accepted.
fn indicator_of(raw: &str) -> Result<Indicator, ToolExecutionError> {
	let raw = raw.trim();
	if raw.len() > 128 {
		return Err(ToolExecutionError::other(
			"an indicator is at most 128 characters",
		));
	}
	static CVE: LazyLock<Regex> =
		LazyLock::new(|| Regex::new(r"(?i)^cve-\d{4}-\d{4,7}$").unwrap());
	if CVE.is_match(raw) {
		return Ok(Indicator::Cve(raw.to_ascii_uppercase()));
	}
	if let Ok(ip) = raw.parse::<IpAddr>() {
		return Ok(Indicator::Ip(ip));
	}
	if let Some((kind, hash)) = hash_of(raw) {
		return Ok(Indicator::Hash(kind, hash));
	}
	if raw.contains('.')
		&& let Ok(name) = super::osint::validate_domain(raw)
	{
		return Ok(Indicator::Domain(
			name.trim_end_matches('.').to_ascii_lowercase(),
		));
	}
	Err(ToolExecutionError::other(format!(
		"'{raw}' is not one of: a CVE ID (CVE-2024-3094), an IPv4 or IPv6 address, a domain \
		 (example.com), or an MD5, SHA-1 or SHA-256 hash"
	)))
}

/// `text` or `file`, as one text and a word on where it came from.
pub(super) fn text_or_file(
	text: Option<&str>,
	file: Option<&str>,
) -> Result<(String, String), ToolExecutionError> {
	let text = text.map(str::trim).filter(|text| !text.is_empty());
	let file = file.map(str::trim).filter(|file| !file.is_empty());
	match (text, file) {
		(Some(_), Some(_)) => {
			Err(ToolExecutionError::other("give `text` or `file`, not both"))
		}
		(Some(text), None) => Ok((text.to_string(), "text".to_string())),
		(None, Some(file)) => {
			let path = resolve_workspace_path(file)?;
			let read = std::fs::read(&path).map_err(|e| {
				ToolExecutionError::other(format!("'{file}' could not be read: {e}"))
			})?;
			if read.len() as u64 > MAX_TEXT_BYTES {
				return Err(ToolExecutionError::other(format!(
					"'{file}' is over {} MiB, which is this tool's limit",
					MAX_TEXT_BYTES / (1024 * 1024)
				)));
			}
			Ok((
				String::from_utf8_lossy(&read).into_owned(),
				format!("file {file}"),
			))
		}
		(None, None) => Err(ToolExecutionError::other("give `text` or `file`")),
	}
}

// ---------------------------------------------------------------------------------------
// ioc_extract
// ---------------------------------------------------------------------------------------

/// Every indicator in a text, each kind in the order it was first met.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Found {
	/// Each address, with where it is reserved, or an empty note.
	pub ipv4: Vec<(String, &'static str)>,
	pub ipv6: Vec<(String, &'static str)>,
	pub domains: Vec<String>,
	pub urls: Vec<String>,
	pub md5: Vec<String>,
	pub sha1: Vec<String>,
	pub sha256: Vec<String>,
	pub cve: Vec<String>,
}

impl Found {
	fn count(&self) -> usize {
		self.ipv4.len()
			+ self.ipv6.len()
			+ self.domains.len()
			+ self.urls.len()
			+ self.md5.len()
			+ self.sha1.len()
			+ self.sha256.len()
			+ self.cve.len()
	}

	fn kinds(&self) -> usize {
		[
			self.ipv4.is_empty(),
			self.ipv6.is_empty(),
			self.domains.is_empty(),
			self.urls.is_empty(),
			self.md5.is_empty(),
			self.sha1.is_empty(),
			self.sha256.is_empty(),
			self.cve.is_empty(),
		]
		.iter()
		.filter(|empty| !**empty)
		.count()
	}
}

fn unique(list: &mut Vec<String>, value: String) {
	if !list.contains(&value) {
		list.push(value);
	}
}

/// Where an address is reserved, as a reader needs to know; an empty note for a public one.
fn reserved(ip: &Ipv4Addr) -> &'static str {
	let [a, b, _, _] = ip.octets();
	if ip.is_loopback() {
		"loopback"
	} else if ip.is_private() {
		"private"
	} else if ip.is_link_local() {
		"link-local"
	} else if ip.is_broadcast() || ip.is_multicast() || ip.is_unspecified() {
		"reserved"
	} else if a == 100 && (64..=127).contains(&b) {
		"shared address space"
	} else if (a, b) == (192, 0) || (a, b) == (198, 51) || (a, b) == (203, 0) {
		"for documentation"
	} else {
		""
	}
}

/// The `2001:db8::/32` and `3fff::/20` blocks are for documentation.
fn documented_v6(ip: &std::net::Ipv6Addr) -> bool {
	let segments = ip.segments();
	(segments[0] == 0x2001 && segments[1] == 0xdb8)
		|| (segments[0] == 0x3fff && (segments[1] & 0xf000) == 0)
}

struct Patterns {
	ipv4: Regex,
	url: Regex,
	domain: Regex,
	hash: Regex,
	cve: Regex,
	/// A candidate: what parses as an address is one, and the rest is left.
	ipv6: Regex,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
	let build = |source: &str| Regex::new(source).expect("a pattern of ours compiles");
	Patterns {
		ipv4: build(r"\b(?:\d{1,3}\.){3}\d{1,3}\b"),
		url: build(r#"(?i)\bhttps?://[^\s<>"'`]+"#),
		domain: build(
			r"(?i)\b(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+(?:[a-z]{2,63}|xn--[a-z0-9-]{2,59})\b",
		),
		hash: build(r"(?i)\b(?:[0-9a-f]{32}|[0-9a-f]{40}|[0-9a-f]{64})\b"),
		cve: build(r"(?i)\bcve-\d{4}-\d{4,7}\b"),
		ipv6: build("(?:^|[^0-9A-Fa-f:])([0-9A-Fa-f]{0,4}(?::[0-9A-Fa-f]{0,4}){2,7})"),
	}
});

/// A last label that ends a file's name or a version, not a domain.
const NOT_A_DOMAIN: &[&str] = &[
	"7z", "apk", "app", "asc", "avi", "bak", "bat", "bib", "bin", "bmp", "bz2", "c", "cfg",
	"class", "cls", "cmd", "conf", "cpp", "crt", "cs", "csv", "der", "dll", "dmg", "doc",
	"docx", "dylib", "env", "epub", "exe", "fd", "flac", "gif", "go", "gz", "h", "htm",
	"html", "ini", "iso", "jar", "java", "jpeg", "jpg", "js", "json", "jsx", "key", "kt",
	"lock", "log", "m4a", "m4v", "mdb", "md", "mkv", "mobi", "mov", "mp3", "mp4", "msi", "o",
	"odb", "odf", "odg", "odp", "ods", "odt", "ogg", "otf", "p12", "pdf", "pem", "pgp", "php",
	"pl", "pm", "png", "ppt", "pptx", "ps1", "pub", "py", "pyc", "rar", "rb", "rs", "rtf",
	"scss", "sh", "so", "sql", "sqlite", "svg", "swf", "swp", "tar", "tex", "tgz", "tif",
	"tiff", "ts", "tsv", "tsx", "ttf", "txt", "vtt", "wav", "webm", "webp", "woff", "woff2",
	"xls", "xlsx", "xml", "xz", "yaml", "yml", "zip",
];

/// The URLs of a text as they are read: without the punctuation a sentence adds after one.
fn urls(text: &str, pattern: &Regex) -> Vec<(usize, usize)> {
	pattern
		.find_iter(text)
		.map(|found| {
			let whole = found.as_str();
			let mut kept =
				whole.trim_end_matches([',', ';', ':', '!', '?', '.', '"', '\'', ']']);
			// A closing parenthesis belongs to the address only when it opened one.
			while kept.ends_with(')') && kept.matches(')').count() > kept.matches('(').count()
			{
				kept = &kept[..kept.len() - 1];
			}
			(found.start(), found.start() + kept.len())
		})
		.collect()
}

pub(crate) fn extract(text: &str) -> Found {
	let mut found = Found::default();
	let patterns = &*PATTERNS;

	// Where each URL is comes first, so a URL's own host is not read again as a domain.
	let spans = urls(text, &patterns.url);
	for &(start, end) in &spans {
		unique(&mut found.urls, text[start..end].to_string());
		if let Ok(url) = Url::parse(&text[start..end])
			// An address in a URL is an address, not a name.
			&& let Some(host) = url.host_str()
			&& host.contains('.')
			&& host.parse::<IpAddr>().is_err()
		{
			unique(&mut found.domains, host.to_ascii_lowercase());
		}
	}
	let inside_url = |at: usize| spans.iter().any(|&(start, end)| at >= start && at < end);

	for candidate in patterns.ipv4.find_iter(text) {
		// `1.2.3.4.5` is a version, not an address, on either side of the dot.
		let after = &text[candidate.end()..];
		if text[..candidate.start()].ends_with('.')
			|| (after.starts_with('.') && after[1..].starts_with(|c: char| c.is_ascii_digit()))
		{
			continue;
		}
		let Ok(ip) = candidate.as_str().parse::<Ipv4Addr>() else {
			continue;
		};
		let pair = (ip.to_string(), reserved(&ip));
		if !found.ipv4.contains(&pair) {
			found.ipv4.push(pair);
		}
	}
	for candidate in patterns.ipv6.captures_iter(text) {
		let Some(candidate) = candidate.get(1) else {
			continue;
		};
		if inside_url(candidate.start()) {
			continue;
		}
		// The pattern stops at a zone (`%eth0`) and may end on a colon a sentence wrote.
		let word = candidate.as_str().trim_matches(':');
		let parsed = word.parse::<IpAddr>().ok().or_else(|| {
			word.rsplit_once(':')
				.and_then(|(head, _)| head.parse().ok())
		});
		if let Some(IpAddr::V6(ip)) = parsed {
			let note = if ip.is_loopback() {
				"loopback"
			} else if documented_v6(&ip) {
				"for documentation"
			} else {
				""
			};
			let pair = (ip.to_string(), note);
			if !found.ipv6.contains(&pair) {
				found.ipv6.push(pair);
			}
		}
	}
	for candidate in patterns.domain.find_iter(text) {
		if inside_url(candidate.start()) {
			continue;
		}
		let domain = candidate.as_str();
		let last = domain.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
		if NOT_A_DOMAIN.contains(&last.as_str()) {
			continue;
		}
		unique(&mut found.domains, domain.to_ascii_lowercase());
	}
	for candidate in patterns.hash.find_iter(text) {
		let hash = candidate.as_str().to_ascii_lowercase();
		match hash.len() {
			32 => unique(&mut found.md5, hash),
			40 => unique(&mut found.sha1, hash),
			_ => unique(&mut found.sha256, hash),
		}
	}
	for candidate in patterns.cve.find_iter(text) {
		unique(&mut found.cve, candidate.as_str().to_ascii_uppercase());
	}
	found
}

#[derive(Debug, Clone, Deserialize)]
pub struct IocExtractArgs {
	/// The text to read. Give this or `file`.
	#[serde(default)]
	pub text: Option<String>,
	/// A text file in the workspace to read. Give this or `text`.
	#[serde(default)]
	pub file: Option<String>,
}

pub struct IocExtract;

impl Tool for IocExtract {
	const NAME: &'static str = "ioc_extract";
	type Error = ToolExecutionError;
	type Args = IocExtractArgs;
	type Output = String;

	fn description(&self) -> String {
		"Pull the indicators out of a text or a file: IPv4 and IPv6 addresses (with a note where one is private or reserved), domains, URLs, MD5, SHA-1 and SHA-256 hashes, and CVE IDs. Read locally; nothing is asked of the network. Check each with ioc_check."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"text":{"type":"string","description":"The text to read; give this or file"},
			"file":{"type":"string","description":"A text file in the workspace; give this or text"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		ioc_extract_exec(&args)
	}
}

fn ioc_extract_exec(args: &IocExtractArgs) -> Result<String, ToolExecutionError> {
	let (text, from) = text_or_file(args.text.as_deref(), args.file.as_deref())?;
	let found = extract(&text);
	let mut out = format!(
		"ioc_extract: {} indicator(s) in {} kind(s) · from {} of {} characters · read locally, nothing asked of the network\n",
		found.count(),
		found.kinds(),
		from,
		text.chars().count()
	);
	let mut section = |kind: &str, found: Vec<String>| {
		if !found.is_empty() {
			out.push_str(&format!("{kind} ({}): {}\n", found.len(), found.join(", ")));
		}
	};
	let noted = |list: &[(String, &'static str)]| {
		list.iter()
			.map(|(address, note)| {
				if note.is_empty() {
					address.clone()
				} else {
					format!("{address} ({note})")
				}
			})
			.collect()
	};
	section("ipv4", noted(&found.ipv4));
	section("ipv6", noted(&found.ipv6));
	section("domain", found.domains.clone());
	section("url", found.urls.clone());
	section("md5", found.md5.clone());
	section("sha1", found.sha1.clone());
	section("sha256", found.sha256.clone());
	section("cve", found.cve.clone());
	out.push_str(
		"these are what the text names; ioc_check says what the sources publish of one\n",
	);
	Ok(out)
}

// ---------------------------------------------------------------------------------------
// ioc_check
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct IocCheckArgs {
	/// A CVE ID such as `CVE-2024-3094`, an IP address, a domain, or an MD5, SHA-1 or SHA-256 hash.
	pub ioc: String,
}

pub struct IocCheck;

impl Tool for IocCheck {
	const NAME: &'static str = "ioc_check";
	type Error = ToolExecutionError;
	type Args = IocCheckArgs;
	type Output = String;

	fn description(&self) -> String {
		"What the public sources publish about one indicator. A CVE: CISA's known-exploited list, the NVD record and the versions OSV says are fixed. An IP address: what Shodan's scanners heard. An address, a domain or a file hash with a VirusTotal key in [keys]: what its engines say. It reports what each source said and when; it does not say whether anything is safe."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["ioc"],"properties":{
			"ioc":{"type":"string","description":"A CVE ID, an IP address, a domain, or an MD5, SHA-1 or SHA-256 hash"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		ioc_check_in(&args, &Endpoints::live(), &keys()).await
	}
}

/// One request to NVD at a time, each the pause after the last.
static NVD: Mutex<Option<Instant>> = Mutex::const_new(None);

pub(super) async fn nvd(url: &Url) -> Result<http::Answer, ToolExecutionError> {
	let mut last = NVD.lock().await;
	if let Some(read_at) = *last
		&& let Some(wait) = NVD_PAUSE.checked_sub(read_at.elapsed())
	{
		tokio::time::sleep(wait).await;
	}
	let answer = http::get(url, "application/json", &[]).await;
	*last = Some(Instant::now());
	answer
}

/// CISA's catalog of known exploited vulnerabilities, by its own names.
#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct Kev {
	#[serde(default, rename = "catalogVersion")]
	pub(super) version: String,
	#[serde(default)]
	pub(super) vulnerabilities: Vec<KevEntry>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct KevEntry {
	#[serde(default, rename = "cveID")]
	pub(super) cve: String,
	#[serde(default, rename = "vendorProject")]
	pub(super) vendor: String,
	#[serde(default)]
	pub(super) product: String,
	#[serde(default, rename = "vulnerabilityName")]
	pub(super) name: String,
	#[serde(default, rename = "dateAdded")]
	pub(super) added: String,
	#[serde(default, rename = "dueDate")]
	pub(super) due: String,
	#[serde(default, rename = "knownRansomwareCampaignUse")]
	pub(super) ransomware: String,
}

/// A source's lines, or why it did not answer.
fn take(
	out: &mut String,
	failures: &mut Vec<String>,
	name: &str,
	answer: Result<String, ToolExecutionError>,
) {
	match answer {
		Ok(said) => {
			out.push_str(&said);
			out.push('\n');
		}
		Err(error) => failures.push(format!("{name}: {error}")),
	}
}

/// CISA's catalog of known exploited vulnerabilities, read once a day.
pub(super) async fn catalog(endpoints: &Endpoints) -> Result<Kev, ToolExecutionError> {
	let url = under(&endpoints.kev, "")?;
	let body = http::daily(&url, "application/json", http::CAP, KEV_FRESH).await?;
	serde_json::from_slice(&body).map_err(|error| {
		ToolExecutionError::other(format!("the answer is not CISA's shape: {error}"))
	})
}

/// What the known-exploited list says of a CVE.
pub(super) fn kev_line(cve: &str, kev: &Kev) -> String {
	match kev.vulnerabilities.iter().find(|entry| entry.cve == cve) {
		Some(entry) => format!(
			"known exploited: yes · on CISA's known-exploited list since {} · federal action due {} · ransomware use: {} · {}",
			date_of(&entry.added).unwrap_or_default(),
			date_of(&entry.due).unwrap_or_default(),
			if entry.ransomware.is_empty() {
				"not stated".to_string()
			} else {
				entry.ransomware.clone()
			},
			cut(
				&format!("{} {}: {}", entry.vendor, entry.product, entry.name),
				160
			)
		),
		None => format!(
			"known exploited: not on CISA's known-exploited list (catalog {}, {} entries)",
			kev.version,
			kev.vulnerabilities.len()
		),
	}
}

/// What the known-exploited list says of a CVE.
async fn exploited(cve: &str, endpoints: &Endpoints) -> Result<String, ToolExecutionError> {
	let kev = catalog(endpoints).await?;
	Ok(kev_line(cve, &kev))
}

/// The score to read, as the end of a line: the primary one of the newest CVSS version, with
/// its vector; `none scored` when the record has none.
pub(super) fn cvss(cve: &Value) -> String {
	// The primary score of the newest version is the one to read.
	let scored = ["cvssMetricV40", "cvssMetricV31", "cvssMetricV30"]
		.iter()
		.find_map(|group| {
			cve["metrics"][*group]
				.as_array()
				.filter(|items| !items.is_empty())
				.map(|items| {
					items
						.iter()
						.find(|item| item["type"] == "Primary")
						.unwrap_or(&items[0])
				})
		})
		.or_else(|| {
			cve["metrics"]["cvssMetricV2"]
				.as_array()
				.and_then(|items| items.first())
		});
	let Some(score) = scored else {
		return " · CVSS: none scored".to_string();
	};
	let data = &score["cvssData"];
	// Version 2 carries no severity word of its own.
	let severity = data["baseSeverity"].as_str().unwrap_or("");
	let space = if severity.is_empty() { "" } else { " " };
	let mut out = format!(
		" · CVSS {} {}{space}{severity}",
		data["version"].as_str().unwrap_or(""),
		data["baseScore"]
	);
	if let Some(vector) = data["vectorString"]
		.as_str()
		.filter(|vector| !vector.is_empty())
	{
		out.push_str(&format!(" · {vector}"));
	}
	out
}

/// The record NVD keeps.
async fn record(cve: &str, endpoints: &Endpoints) -> Result<String, ToolExecutionError> {
	let mut url = under(&endpoints.nvd, "")?;
	url.query_pairs_mut().append_pair("cveId", cve);
	let answer = nvd(&url).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	let value = http::json(&answer)?;
	let Some(cve) = value["vulnerabilities"]
		.as_array()
		.and_then(|items| items.first())
		.map(|item| &item["cve"])
	else {
		return Ok("NVD: no record of this ID".to_string());
	};
	let text = |key: &str| cve[key].as_str().unwrap_or("").trim().to_string();
	let mut out = format!(
		"NVD: published {} · last modified {} · status {}",
		date_of(&text("published")).unwrap_or(""),
		date_of(&text("lastModified")).unwrap_or(""),
		text("vulnStatus")
	);
	out.push_str(&cvss(cve));
	let weaknesses: Vec<&str> = cve["weaknesses"]
		.as_array()
		.into_iter()
		.flatten()
		.flat_map(|kind| kind["description"].as_array().into_iter().flatten())
		.filter_map(|description| description["value"].as_str())
		.take(4)
		.collect();
	if !weaknesses.is_empty() {
		out.push_str(&format!(" · {}", weaknesses.join(", ")));
	}
	out.push('\n');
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
	out.push_str(&format!("  {}\n", xml::one_line(&[cut(first, 400)])));
	let references: Vec<&str> = cve["references"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(|reference| reference["url"].as_str())
		.collect();
	if !references.is_empty() {
		out.push_str(&format!(
			"  {} reference(s) · first {}\n",
			references.len(),
			references[0]
		));
	}
	Ok(out)
}

/// What OSV holds, and the versions it says are fixed.
async fn fixed(cve: &str, endpoints: &Endpoints) -> Result<String, ToolExecutionError> {
	let url = under(&endpoints.osv, &format!("/{cve}"))?;
	let answer = http::get(&url, "application/json", &[]).await?;
	if answer.status == 404 {
		return Ok("OSV: no record of this ID".to_string());
	}
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	let value = http::json(&answer)?;
	let mut fixed: Vec<String> = Vec::new();
	for affected in value["affected"].as_array().into_iter().flatten() {
		let package = affected["package"]["name"].as_str().unwrap_or("");
		for range in affected["ranges"].as_array().into_iter().flatten() {
			for event in range["events"].as_array().into_iter().flatten() {
				if let Some(version) = event["fixed"].as_str() {
					unique(
						&mut fixed,
						if package.is_empty() {
							version.to_string()
						} else {
							format!("{package} {version}")
						},
					);
				}
			}
		}
	}
	fixed.truncate(8);
	let aliases: Vec<&str> = value["aliases"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(Value::as_str)
		.take(4)
		.collect();
	let mut out = format!(
		"OSV: published {}",
		date_of(value["published"].as_str().unwrap_or("")).unwrap_or("")
	);
	if let Some(summary) = value["summary"]
		.as_str()
		.filter(|summary| !summary.is_empty())
	{
		out.push_str(&format!(" · {}", cut(summary, 160)));
	}
	if !aliases.is_empty() {
		out.push_str(&format!(" · alias {}", aliases.join(", ")));
	}
	out.push_str(&format!(
		" · fixed in: {}",
		if fixed.is_empty() {
			"(no fixed version named)".to_string()
		} else {
			fixed.join(", ")
		}
	));
	Ok(out)
}

/// What VirusTotal's engines say of what is at `tail` under its API. It needs a key.
async fn engines(
	tail: &str,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let Some(key) = keys.get("virustotal") else {
		return Err(ToolExecutionError::other(
			"VirusTotal needs a key: set `virustotal` in [keys] in the configuration",
		));
	};
	let url = under(&endpoints.virustotal, tail)?;
	let answered = async {
		let answer = http::get(&url, "application/json", &[("x-apikey", key)]).await?;
		if !answer.ok() {
			return Err(http::refused(&answer));
		}
		http::json(&answer)
	}
	.await
	.map_err(|error| ToolExecutionError::other(keys.redact(&error.to_string())))?;
	let attributes = &answered["data"]["attributes"];
	let stats = &attributes["last_analysis_stats"];
	let number = |name: &str| stats[name].as_u64().unwrap_or(0);
	let total: u64 = [
		"harmless",
		"malicious",
		"suspicious",
		"undetected",
		"timeout",
		"failure",
	]
	.iter()
	.map(|name| number(name))
	.sum();
	if total == 0 {
		return Ok("VirusTotal: no analysis on record".to_string());
	}
	Ok(format!(
		"VirusTotal: {} of {total} engines call it malicious, {} suspicious · last analyzed {} · reputation {}",
		number("malicious"),
		number("suspicious"),
		attributes["last_analysis_date"]
			.as_i64()
			.map(dates::stamp)
			.unwrap_or_default(),
		attributes["reputation"]
	))
}

/// What each source answered, as lines. `Err` when not one of them did.
async fn checked(
	indicator: &Indicator,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let mut out = String::new();
	let mut failures: Vec<String> = Vec::new();
	let urls: Vec<String> = match indicator {
		Indicator::Cve(cve) => {
			let (list, nvd_record, osv) = future::join3(
				exploited(cve, endpoints),
				record(cve, endpoints),
				fixed(cve, endpoints),
			)
			.await;
			take(&mut out, &mut failures, "CISA's known-exploited list", list);
			take(&mut out, &mut failures, "NVD", nvd_record);
			take(&mut out, &mut failures, "OSV", osv);
			vec![
				endpoints.kev.clone(),
				format!("{}?cveId={cve}", endpoints.nvd),
				format!("{}/{cve}", endpoints.osv),
			]
		}
		Indicator::Ip(ip) => {
			let scan = internetdb(ip, endpoints).await.map(|scan| {
				format!(
					"Shodan InternetDB: {}",
					scan.map(|scan| scan.said())
						.unwrap_or_else(|| "nothing on record for this address".to_string())
				)
			});
			take(&mut out, &mut failures, "Shodan InternetDB", scan);
			// With no key the engines are not asked, and the answer says so.
			if let Some(tail) = keys
				.get("virustotal")
				.map(|_| format!("/ip_addresses/{ip}"))
			{
				take(
					&mut out,
					&mut failures,
					"VirusTotal",
					engines(&tail, endpoints, keys).await,
				);
			} else {
				out.push_str(
					"VirusTotal: not asked (no key: set `virustotal` in [keys] for engine results)\n",
				);
			}
			vec![format!(
				"{}/{ip}",
				endpoints.internetdb.trim_end_matches('/')
			)]
		}
		Indicator::Domain(domain) => {
			take(
				&mut out,
				&mut failures,
				"VirusTotal",
				engines(&format!("/domains/{domain}"), endpoints, keys).await,
			);
			vec![format!("{}/domains/{domain}", endpoints.virustotal)]
		}
		Indicator::Hash(_, hash) => {
			take(
				&mut out,
				&mut failures,
				"VirusTotal",
				engines(&format!("/files/{hash}"), endpoints, keys).await,
			);
			vec![format!("{}/files/{hash}", endpoints.virustotal)]
		}
	};
	if out.is_empty() {
		return Err(ToolExecutionError::other(format!(
			"no source answered: {}",
			failures.join("; ")
		)));
	}
	for failure in &failures {
		out.push_str(failure);
		out.push('\n');
	}
	out.push_str(&format!("urls: {}\n", urls.join(" · ")));
	Ok(out)
}

pub(crate) async fn ioc_check_in(
	args: &IocCheckArgs,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let indicator = indicator_of(&args.ioc)?;
	// A domain or a file hash has the engines alone, so without a key there is nothing to ask.
	if keys.get("virustotal").is_none() {
		match &indicator {
			Indicator::Domain(domain) => {
				return Err(ToolExecutionError::other(format!(
					"no source without a key screens a domain: set `virustotal` in [keys] for \
					 VirusTotal's engines; dns_lookup, rdap_lookup, cert_history and tls_cert say what a \
					 name publishes ({domain})"
				)));
			}
			Indicator::Hash(kind, hash) => {
				return Err(ToolExecutionError::other(format!(
					"a file hash is screened by VirusTotal alone among these sources, which needs a \
					 key: set `virustotal` in [keys] ({kind} {hash})"
				)));
			}
			_ => {}
		}
	}
	let said = checked(&indicator, endpoints, keys).await?;
	Ok(format!(
		"ioc_check: {} · {} · asked {} · what each source published, with its date; a list that does not name it is not a finding of safety\n{said}",
		indicator.shown(),
		indicator.kind(),
		now()
	))
}

#[cfg(test)]
mod tests {
	use std::time::Instant;

	use super::*;
	use crate::loop_v1::tools::http::standin::{self, Seen};

	const KEV: &str = r#"{"title":"CISA Catalog of Known Exploited Vulnerabilities","catalogVersion":"2026.12.04","count":2,"vulnerabilities":[
{"cveID":"CVE-2024-3094","vendorProject":"XZ","product":"XZ Utils","vulnerabilityName":"XZ Utils Malicious Code Vulnerability","dateAdded":"2024-04-04T00:00:00.0000Z","shortDescription":"Malicious code.","requiredAction":"Apply updates.","dueDate":"2024-04-25T00:00:00.0000Z","knownRansomwareCampaignUse":"Known","notes":""},
{"cveID":"CVE-2025-2222","vendorProject":"Example","product":"Gateway","vulnerabilityName":"Example Gateway Injection Vulnerability","dateAdded":"2025-02-01T00:00:00.0000Z","dueDate":"2025-02-22T00:00:00.0000Z","knownRansomwareCampaignUse":"Unknown"}
]}"#;

	const NVD: &str = r#"{"resultsPerPage":1,"startIndex":0,"totalResults":1,"format":"NVD_CVE","version":"2.0","timestamp":"2026-12-05T19:01:52.626","vulnerabilities":[{"cve":{"id":"CVE-2024-3094","sourceIdentifier":"secalert@redhat.com","published":"2024-03-29T17:15:21.150","lastModified":"2026-11-23T14:17:21.190","vulnStatus":"Modified","descriptions":[{"lang":"en","value":"Malicious code was discovered in the upstream tarballs of xz, starting with version 5.6.0. \r\nThrough a series of complex obfuscations, the liblzma build process extracts a prebuilt file."},{"lang":"es","value":"Se descubrió código malicioso."}],"metrics":{"cvssMetricV31":[{"source":"secalert@redhat.com","type":"Secondary","cvssData":{"version":"3.1","vectorString":"CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H","baseScore":10.0,"baseSeverity":"CRITICAL"},"exploitabilityScore":3.9,"impactScore":5.9},{"source":"nvd@nist.gov","type":"Primary","cvssData":{"version":"3.1","vectorString":"CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H","baseScore":10.0,"baseSeverity":"CRITICAL"}}]},"weaknesses":[{"description":[{"lang":"en","value":"CWE-506"}]}],"references":[{"url":"https://access.redhat.com/security/cve/CVE-2024-3094","source":"secalert@redhat.com"},{"url":"http://www.openwall.com/lists/oss-security/2024/03/29/10","source":"credential@vulnerability.org"}],"cveTags":[]}}]}"#;

	const NVD_EMPTY: &str = r#"{"resultsPerPage":0,"startIndex":0,"totalResults":0,"format":"NVD_CVE","version":"2.0","timestamp":"2026-12-05T19:01:52.826","vulnerabilities":[]}"#;

	const OSV: &str = r#"{"id":"CVE-2025-1111","summary":"Example Gateway: injected commands","details":"Long.","aliases":["GHSA-xxxx-yyyy-zzzz"],"published":"2025-01-20T10:00:00.000Z","modified":"2026-01-01T00:00:00Z","affected":[{"package":{"ecosystem":"Go","name":"github.com/example/gateway"},"ranges":[{"type":"SEMVER","events":[{"introduced":"0"},{"fixed":"1.4.2"}]},{"type":"GIT","repo":"https://github.com/example/gateway","events":[{"introduced":"0"},{"fixed":"a1b2c3"}]}]},{"package":null,"ranges":[{"type":"GIT","events":[{"introduced":"2d7d862"},{"last_affected":"fd1b975"}]}]}],"references":[{"type":"WEB","url":"https://example.test/advisory"}]}"#;

	const ENGINES: &str = r#"{"data":{"id":"8.8.8.8","type":"ip_address","attributes":{"last_analysis_stats":{"harmless":90,"malicious":3,"suspicious":1,"undetected":0,"timeout":0,"failure":0},"last_analysis_date":1767225600,"reputation":0}}}"#;

	const NO_ANALYSIS: &str = r#"{"data":{"id":"8.8.8.4","type":"ip_address","attributes":{"last_analysis_stats":{}}}}"#;

	fn sources() -> (Endpoints, Seen) {
		let (base, seen) = standin::serve(vec![
			standin::route("/kev", 200, "application/json", KEV),
			standin::route("/nvd", 200, "application/json", NVD),
			standin::route("/nvd-empty", 200, "application/json", NVD_EMPTY),
			standin::route("/nvd-busy", 503, "text/plain", "later"),
			standin::route("/kev-busy", 503, "text/plain", "later"),
			standin::route("/osv-refused/CVE-1999-0001", 503, "text/plain", "later"),
			// What no route names is a 404: OSV without a record.
			standin::route("/osv/CVE-2025-1111", 200, "application/json", OSV),
			standin::route(
				"/internetdb/8.8.8.8",
				200,
				"application/json",
				r#"{"cpes":[],"hostnames":["dns.google"],"ip":"8.8.8.8","ports":[53,443],"tags":[],"vulns":["CVE-1999-0001"]}"#,
			),
			standin::route("/vt/ip_addresses/8.8.8.8", 200, "application/json", ENGINES),
			standin::route(
				"/vt/ip_addresses/8.8.8.4",
				200,
				"application/json",
				NO_ANALYSIS,
			),
			standin::route(
				"/vt-refused/ip_addresses/8.8.8.8",
				401,
				"application/json",
				r#"{"message":"Invalid key FAKEVTKEY0123456789"}"#,
			),
		]);
		let endpoints = Endpoints {
			kev: format!("{base}/kev"),
			nvd: format!("{base}/nvd"),
			osv: format!("{base}/osv"),
			internetdb: format!("{base}/internetdb"),
			virustotal: format!("{base}/vt"),
			..Endpoints::live()
		};
		(endpoints, seen)
	}

	fn keyed() -> Keys {
		serde_json::from_str(r#"{"virustotal":"FAKEVTKEY0123456789"}"#).unwrap()
	}

	fn sibling(url: &str, path: &str) -> String {
		format!(
			"{}{path}",
			Url::parse(url).unwrap().origin().ascii_serialization()
		)
	}

	async fn says(result: Result<String, ToolExecutionError>) -> String {
		match result {
			Ok(found) => panic!("the call was followed: {found}"),
			Err(error) => error.to_string(),
		}
	}

	const TEXT: &str = "From 203.0.113.9 the host mail.evil-example.com served https://evil-example.com/login?next=/home, then http://93.184.215.14/payload.exe.\nSHA-256 4ec2d2ad14563fec16af62c6e1959fe7351b6559962d82c87de8eff5dee8d665 md5 d41d8cd98f00b204e9800998ecf8427e sha1 da39a3ee5e6b4b0d3255bfef95601890afd80709.\nCVE-2024-3094 and cve-2021-44228. Version 1.2.3.4.5, report.pdf, 10.0.0.5, 2001:db8::1 and [2606:2800::1]:443. Time 12:30:45. See (https://a.test/Foo_(bar)) and https://b.test/x).\nAgain 203.0.113.9, mail.evil-example.com and CVE-2024-3094.";

	#[test]
	fn the_indicators_of_a_text_come_out_once_each_with_their_notes() {
		let found = extract(TEXT);
		assert_eq!(
			found.ipv4,
			[
				("203.0.113.9".to_string(), "for documentation"),
				("93.184.215.14".to_string(), ""),
				("10.0.0.5".to_string(), "private"),
			]
		);
		assert_eq!(
			found.ipv6,
			[
				("2001:db8::1".to_string(), "for documentation"),
				("2606:2800::1".to_string(), "")
			]
		);
		// A URL's host is a domain once; an address in a URL is not a name.
		assert_eq!(
			found.domains,
			[
				"evil-example.com",
				"a.test",
				"b.test",
				"mail.evil-example.com"
			]
		);
		assert_eq!(
			found.urls,
			[
				"https://evil-example.com/login?next=/home",
				"http://93.184.215.14/payload.exe",
				"https://a.test/Foo_(bar)",
				"https://b.test/x"
			]
		);
		assert_eq!(found.md5, ["d41d8cd98f00b204e9800998ecf8427e"]);
		assert_eq!(found.sha1, ["da39a3ee5e6b4b0d3255bfef95601890afd80709"]);
		assert_eq!(
			found.sha256,
			["4ec2d2ad14563fec16af62c6e1959fe7351b6559962d82c87de8eff5dee8d665"]
		);
		assert_eq!(found.cve, ["CVE-2024-3094", "CVE-2021-44228"]);
		assert_eq!((found.count(), found.kinds()), (18, 8));

		let said = ioc_extract_exec(&IocExtractArgs {
			text: Some(TEXT.to_string()),
			file: None,
		})
		.unwrap();
		assert!(
			said.starts_with("ioc_extract: 18 indicator(s) in 8 kind(s) · from text of ")
				&& said.contains(" characters · read locally, nothing asked of the network\n"),
			"{said}"
		);
		assert!(
			said.contains(
				"ipv4 (3): 203.0.113.9 (for documentation), 93.184.215.14, 10.0.0.5 (private)\n"
			),
			"{said}"
		);
		assert!(
			said.contains("cve (2): CVE-2024-3094, CVE-2021-44228\n"),
			"{said}"
		);
		assert!(
			said.ends_with(
				"these are what the text names; ioc_check says what the sources publish of one\n"
			),
			"{said}"
		);

		// What is not an indicator stays out: a version, a file's name, a time, a MAC address.
		let quiet = extract("v1.2.3.4.5 report.pdf 12:30:45 00:1A:2B:3C:4D:5E 999.1.1.1");
		assert_eq!(quiet.count(), 0, "{quiet:?}");
		// A punycode name is a domain.
		assert_eq!(
			extract("see xn--bcher-kva.example.").domains,
			["xn--bcher-kva.example"]
		);
	}

	#[test]
	fn text_or_file_says_what_is_wrong_with_the_call() {
		assert!(text_or_file(Some(" a "), Some("b.rs")).is_err());
		assert!(text_or_file(None, None).is_err());
		assert!(text_or_file(Some("  "), None).is_err());
		assert_eq!(
			text_or_file(Some(" hello "), None).unwrap(),
			("hello".to_string(), "text".to_string())
		);
		// A file of the workspace is read; one outside it, or missing, is refused.
		let (read, from) = text_or_file(None, Some("Cargo.toml")).unwrap();
		assert_eq!(from, "file Cargo.toml");
		assert!(read.starts_with("[package]"), "{}", &read[..40]);
		let outside = text_or_file(None, Some("/etc/hostname")).unwrap_err();
		assert!(
			outside.to_string().contains("outside workspace"),
			"{outside}"
		);
		let missing = text_or_file(None, Some("no-such-file.txt")).unwrap_err();
		assert!(
			missing.to_string().contains("could not be read"),
			"{missing}"
		);
	}

	#[test]
	fn an_indicator_is_known_by_its_shape() {
		assert_eq!(
			indicator_of(" cve-2024-3094 ").unwrap(),
			Indicator::Cve("CVE-2024-3094".to_string())
		);
		assert!(
			indicator_of("AS15169").is_err(),
			"an AS number is for rdap_lookup"
		);
		assert!(indicator_of("2606:2800::1").is_ok());
		assert!(indicator_of("d41d8cd98f00b204e9800998ecf8427e").is_ok());
		assert_eq!(
			indicator_of("Example.COM.").unwrap(),
			Indicator::Domain("example.com".to_string())
		);
		assert_eq!(hash_of("zz"), None);
	}

	#[tokio::test]
	async fn a_cve_is_read_from_the_list_the_record_and_the_fixes() {
		let (endpoints, _) = sources();
		let found = ioc_check_in(
			&IocCheckArgs {
				ioc: "cve-2024-3094".to_string(),
			},
			&endpoints,
			&Keys::default(),
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			found.starts_with(
				"ioc_check: CVE-2024-3094 · CVE · asked 20"
			) && found.contains(" · what each source published, with its date; a list that does not name it is not a finding of safety\n"),
			"{found}"
		);
		assert!(
			found.contains(
				"known exploited: yes · on CISA's known-exploited list since 2024-04-04 · federal action due 2024-04-25 · ransomware use: Known · XZ XZ Utils: XZ Utils Malicious Code Vulnerability\n"
			),
			"{found}"
		);
		// The primary score of the list is read, not the first one.
		assert!(
			found.contains(
				"NVD: published 2024-03-29 · last modified 2026-11-23 · status Modified · CVSS 3.1 10.0 CRITICAL · CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H · CWE-506\n"
			),
			"{found}"
		);
		assert!(
			found.contains("  Malicious code was discovered in the upstream tarballs of xz, starting with version 5.6.0.\n"),
			"{found}"
		);
		assert!(
			found.contains(
				"  2 reference(s) · first https://access.redhat.com/security/cve/CVE-2024-3094\n"
			),
			"{found}"
		);
		assert!(found.contains("OSV: no record of this ID\n"), "{found}");
		assert!(
			found.contains("urls: http://127.0.0.1:")
				&& found.contains("/nvd?cveId=CVE-2024-3094 · ")
				&& found.ends_with("/osv/CVE-2024-3094\n"),
			"{found}"
		);
	}

	#[tokio::test]
	async fn a_cve_off_the_list_reads_its_fixes_and_an_empty_record_says_so() {
		let (endpoints, seen) = sources();
		let mut endpoints = endpoints;
		endpoints.nvd = sibling(&endpoints.nvd, "/nvd-empty");
		let found = ioc_check_in(
			&IocCheckArgs {
				ioc: "CVE-2025-1111".to_string(),
			},
			&endpoints,
			&Keys::default(),
		)
		.await
		.unwrap();
		assert!(
			found.contains(
				"known exploited: not on CISA's known-exploited list (catalog 2026.12.04, 2 entries)\n"
			),
			"{found}"
		);
		assert!(found.contains("NVD: no record of this ID\n"), "{found}");
		assert!(
			found.contains(
				"OSV: published 2025-01-20 · Example Gateway: injected commands · alias GHSA-xxxx-yyyy-zzzz · fixed in: github.com/example/gateway 1.4.2, github.com/example/gateway a1b2c3\n"
			),
			"{found}"
		);
		// The list is read once for this process: the second call did not ask for it again.
		assert_eq!(
			seen.lock()
				.unwrap()
				.iter()
				.filter(|line| line.starts_with("GET /kev "))
				.count(),
			1,
			"{:?}",
			seen.lock().unwrap()
		);
	}

	#[tokio::test]
	async fn nvd_is_asked_no_faster_than_it_allows() {
		let (endpoints, seen) = sources();
		let started = Instant::now();
		for _ in 0..2 {
			record("CVE-2024-3094", &endpoints).await.unwrap();
		}
		assert!(started.elapsed() >= NVD_PAUSE, "{:?}", started.elapsed());
		assert_eq!(
			seen.lock()
				.unwrap()
				.iter()
				.filter(|line| line.starts_with("GET /nvd?cveId="))
				.count(),
			2
		);
	}

	#[tokio::test]
	async fn an_address_is_read_by_the_scanners_and_by_the_engines_with_a_key() {
		let (endpoints, seen) = sources();
		let args = IocCheckArgs {
			ioc: "8.8.8.8".to_string(),
		};
		let found = ioc_check_in(&args, &endpoints, &Keys::default())
			.await
			.unwrap();
		assert!(
			found.contains(
				"Shodan InternetDB: ports 53, 443 · host names dns.google · vulnerabilities named: CVE-1999-0001 · tags none\nVirusTotal: not asked (no key: set `virustotal` in [keys] for engine results)\n"
			),
			"{found}"
		);
		let found = ioc_check_in(&args, &endpoints, &keyed()).await.unwrap();
		assert!(
			found.contains(
				"VirusTotal: 3 of 94 engines call it malicious, 1 suspicious · last analyzed 2026-01-01T00:00:00Z · reputation 0\n"
			),
			"{found}"
		);
		// The key went in its own header, and nowhere else.
		let asked = seen.lock().unwrap().clone();
		let vt = asked
			.iter()
			.find(|line| line.contains("/vt/ip_addresses/8.8.8.8"))
			.unwrap();
		assert!(vt.contains("x-apikey: FAKEVTKEY0123456789; "), "{vt}");
		// The key went in its header and not into the address.
		assert!(
			vt.starts_with("GET /vt/ip_addresses/8.8.8.8 HTTP/1.1 | "),
			"{vt}"
		);

		// An address the scans have not heard of, and the engines have not analysed.
		let args = IocCheckArgs {
			ioc: "8.8.8.4".to_string(),
		};
		let found = ioc_check_in(&args, &endpoints, &keyed()).await.unwrap();
		assert!(
			found.contains("Shodan InternetDB: nothing on record for this address\n")
				&& found.contains("VirusTotal: no analysis on record\n"),
			"{found}"
		);
	}

	#[tokio::test]
	async fn a_refused_engine_never_shows_the_key_and_a_domain_or_hash_needs_one() {
		let (endpoints, _) = sources();
		let mut endpoints = endpoints;
		endpoints.virustotal = sibling(&endpoints.virustotal, "/vt-refused");
		let found = ioc_check_in(
			&IocCheckArgs {
				ioc: "8.8.8.8".to_string(),
			},
			&endpoints,
			&keyed(),
		)
		.await
		.unwrap();
		assert!(
			found.contains("VirusTotal: 127.0.0.1 answered 401")
				&& found.contains("Invalid key [key]"),
			"{found}"
		);
		assert!(!found.contains("FAKEVTKEY"), "{found}");

		for (ioc, wanted) in [
			("evil.example", "no source without a key screens a domain"),
			(
				"d41d8cd98f00b204e9800998ecf8427e",
				"a file hash is screened by VirusTotal alone",
			),
		] {
			let said = says(
				ioc_check_in(
					&IocCheckArgs {
						ioc: ioc.to_string(),
					},
					&endpoints,
					&Keys::default(),
				)
				.await,
			)
			.await;
			assert!(said.contains(wanted), "{said}");
			assert!(said.contains("set `virustotal` in [keys]"), "{said}");
		}
	}

	#[tokio::test]
	async fn when_no_source_answers_the_call_fails_with_every_reason() {
		let (endpoints, _) = sources();
		let mut endpoints = endpoints;
		endpoints.kev = sibling(&endpoints.kev, "/kev-busy");
		endpoints.nvd = sibling(&endpoints.nvd, "/nvd-busy");
		endpoints.osv = sibling(&endpoints.osv, "/osv-refused");
		let said = says(
			ioc_check_in(
				&IocCheckArgs {
					ioc: "CVE-1999-0001".to_string(),
				},
				&endpoints,
				&Keys::default(),
			)
			.await,
		)
		.await;
		assert!(
			said.contains(
				"no source answered: CISA's known-exploited list: 127.0.0.1 answered 503: later; NVD: 127.0.0.1 answered 503: later; OSV: 127.0.0.1 answered 503: later"
			),
			"{said}"
		);

		// One source failing is said beside the others' answers, and an empty record is an answer.
		let (mut endpoints, _) = sources();
		endpoints.nvd = sibling(&endpoints.nvd, "/nvd-busy");
		let found = ioc_check_in(
			&IocCheckArgs {
				ioc: "CVE-2024-3094".to_string(),
			},
			&endpoints,
			&Keys::default(),
		)
		.await
		.unwrap();
		assert!(found.contains("known exploited: yes"), "{found}");
		assert!(
			found.contains("NVD: 127.0.0.1 answered 503: later\n"),
			"{found}"
		);
		assert!(found.contains("OSV: no record of this ID\n"), "{found}");
	}

	/// Live smoke, run by hand, with no key:
	/// `cargo test --locked -- --ignored live_`
	#[tokio::test]
	#[ignore = "makes real network requests"]
	async fn live_checks_without_a_key() {
		let endpoints = Endpoints::live();
		for ioc in ["CVE-2024-3094", "8.8.8.8", "cve-1999-0001"] {
			let args = IocCheckArgs {
				ioc: ioc.to_string(),
			};
			let found = ioc_check_in(&args, &endpoints, &Keys::default())
				.await
				.unwrap_or_else(|error| format!("(not answered) {error}"));
			eprintln!("--- {ioc}\n{found}");
		}
	}
}
