//! What an indicator is, and `ioc_extract`: the indicators a text or a workspace file names,
//! read locally, with nothing asked of the network.

use std::{
	net::{IpAddr, Ipv4Addr},
	sync::LazyLock,
};

use regex::Regex;
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::loop_v1::tools::osint::validate_domain;
use crate::loop_v1::tools::workspace::resolve_workspace_path;

/// The most text one call reads.
const MAX_TEXT_BYTES: u64 = 4 * 1024 * 1024;

/// What an indicator is, by its shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Indicator {
	Cve(String),
	Ip(IpAddr),
	Domain(String),
	/// An MD5, a SHA-1 or a SHA-256, by its kind and its digits.
	Hash(&'static str, String),
}

impl Indicator {
	pub(super) fn kind(&self) -> &'static str {
		match self {
			Self::Cve(_) => "CVE",
			Self::Ip(_) => "IP address",
			Self::Domain(_) => "domain",
			Self::Hash(kind, _) => kind,
		}
	}

	pub(super) fn shown(&self) -> String {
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
pub(super) fn indicator_of(raw: &str) -> Result<Indicator, ToolExecutionError> {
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
		&& let Ok(name) = validate_domain(raw)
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
pub fn text_or_file(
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

/// Every indicator in a text, each kind in the order it was first met.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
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
	pub(crate) fn count(&self) -> usize {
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

pub(super) fn unique(list: &mut Vec<String>, value: String) {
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

pub fn extract(text: &str) -> Found {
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

#[cfg(test)]
mod tests {
	use super::*;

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
}
