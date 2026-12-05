//! `rdap_lookup`, `cert_history` and `host_profile`: who a name, a network and an address are
//! registered to, as the registries, the certificate logs and the scanners publish it.
//!
//! An answer says which source gave it and when. It is not a source: each ends with the address
//! it was read from, for `web_fetch` to keep as one.

use std::net::IpAddr;

use futures::future;
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{http, osint::cut, osint::validate_domain, xml};
use crate::loop_v1::memory::{date_of, now};

/// The most issuances one call shows unless asked for fewer.
const DEFAULT_ISSUANCES: usize = 20;
/// The most one call shows.
const MAX_ISSUANCES: usize = 100;
/// The most distinct names and issuers one call names.
const NAMES_SHOWN: usize = 40;
const ISSUERS_SHOWN: usize = 5;

/// Where each source is asked. The real one; a test gives its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Endpoints {
	pub rdap: String,
	pub certspotter: String,
	pub internetdb: String,
	pub ripestat: String,
	pub nvd: String,
	pub kev: String,
	pub osv: String,
	pub virustotal: String,
}

impl Endpoints {
	pub(crate) fn live() -> Self {
		Self {
			rdap: "https://rdap.org".to_string(),
			certspotter: "https://api.certspotter.com/v1/issuances".to_string(),
			internetdb: "https://internetdb.shodan.io".to_string(),
			ripestat: "https://stat.ripe.net/data/prefix-overview/data.json".to_string(),
			nvd: "https://services.nvd.nist.gov/rest/json/cves/2.0".to_string(),
			kev: "https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json".to_string(),
			osv: "https://api.osv.dev/v1/vulns".to_string(),
			virustotal: "https://www.virustotal.com/api/v3".to_string(),
		}
	}
}

/// `base` with `tail` under its path.
pub(super) fn under(base: &str, tail: &str) -> Result<Url, ToolExecutionError> {
	let mut url = Url::parse(base)
		.map_err(|e| ToolExecutionError::other(format!("invalid address: {e}")))?;
	let mut path = url.path().trim_end_matches('/').to_string();
	path.push_str(tail);
	url.set_path(&path);
	Ok(url)
}

/// The host an address names, or the address when it is not one.
pub(super) fn host_of(address: &str) -> &str {
	let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
	let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
	let authority = authority
		.rsplit_once('@')
		.map_or(authority, |(_, host)| host);
	if authority.starts_with('[') {
		authority
			.split_once(']')
			.map_or(authority, |(host, _)| host)
	} else {
		authority
			.split_once(':')
			.map_or(authority, |(host, _)| host)
	}
}

/// `asked a.com`, or `a.com → b.org` when the first sent the call on.
pub(super) fn route_of(asked: &str, answered: &str) -> String {
	let (from, to) = (host_of(asked), host_of(answered));
	if from == to {
		format!("asked {from}")
	} else {
		format!("asked {from} → {to}")
	}
}

/// A domain as it is registered: small letters, no final dot, no scheme.
pub(super) fn domain(raw: &str) -> Result<String, ToolExecutionError> {
	Ok(validate_domain(raw)?
		.trim_end_matches('.')
		.to_ascii_lowercase())
}

// ---------------------------------------------------------------------------------------
// rdap_lookup
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct RdapLookupArgs {
	/// A domain such as `example.com`, an IP address, or an AS number such as `AS15169`.
	pub name: String,
}

pub struct RdapLookup;

impl Tool for RdapLookup {
	const NAME: &'static str = "rdap_lookup";
	type Error = ToolExecutionError;
	type Args = RdapLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"Who a domain, an IP address or an AS number is registered to, from the registries through rdap.org: a domain's registrar, dates and name servers; a network's range and registrant; the holder of an AS. Says which registry answered."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["name"],"properties":{
			"name":{"type":"string","description":"A domain such as example.com, an IP address, or an AS number such as AS15169"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		rdap_lookup_in(&args, &Endpoints::live()).await
	}
}

/// What a name is: a domain, an address, or a system number.
enum Ask {
	Domain(String),
	Ip(IpAddr),
	Autnum(u32),
}

fn ask_of(raw: &str) -> Result<Ask, ToolExecutionError> {
	let raw = raw.trim();
	if let Ok(ip) = raw.parse::<IpAddr>() {
		return Ok(Ask::Ip(ip));
	}
	// `AS15169` and `15169` are the same number.
	let digits = raw
		.get(2..)
		.filter(|_| {
			raw.get(..2)
				.is_some_and(|head| head.eq_ignore_ascii_case("as"))
		})
		.unwrap_or(raw);
	if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
		return digits
			.parse::<u32>()
			.map(Ask::Autnum)
			.map_err(|_| ToolExecutionError::other("an AS number is at most 4294967295"));
	}
	let name = domain(raw)?;
	if !name.contains('.') {
		return Err(ToolExecutionError::other(
			"a domain is registered under a top-level one, such as example.com",
		));
	}
	Ok(Ask::Domain(name))
}

pub(crate) async fn rdap_lookup_in(
	args: &RdapLookupArgs,
	endpoints: &Endpoints,
) -> Result<String, ToolExecutionError> {
	let (kind, tail, shown) = match ask_of(&args.name)? {
		Ask::Domain(name) => ("domain", format!("/domain/{name}"), name.clone()),
		Ask::Ip(ip) => ("ip", format!("/ip/{ip}"), ip.to_string()),
		Ask::Autnum(number) => ("autnum", format!("/autnum/{number}"), format!("AS{number}")),
	};
	let url = under(&endpoints.rdap, &tail)?;
	let answer = http::get(&url, "application/rdap+json, application/json;q=0.9", &[]).await?;
	let mut out = format!(
		"rdap_lookup: {kind} {shown} · {} · {}\n",
		route_of(url.as_str(), &answer.final_url),
		now()
	);
	if !answer.ok() {
		// A registry that has no record says so with a 404 and a reason.
		if answer.status == 404 {
			return Ok(format!("{out}no record: {}\n", why_not(&answer.body)));
		}
		return Err(http::refused(&answer));
	}
	let value = http::json(&answer)?;
	let read = card(&value);
	if read.is_empty() {
		return Ok(format!(
			"{out}an answer this tool does not shape: {}\nrecord: {}\n",
			http::first_words(&answer.body, 600),
			answer.final_url
		));
	}
	out.push_str(&read);
	out.push_str(&format!("record: {}\n", answer.final_url));
	Ok(out)
}

/// Why a registry has no record, in its own words.
fn why_not(body: &[u8]) -> String {
	let read = serde_json::from_slice::<Value>(body).ok();
	match read {
		Some(value) => {
			let title = value["title"].as_str().unwrap_or("Not Found");
			let description = xml::without_markup(value["description"].as_str().unwrap_or(""));
			if description.is_empty() {
				title.to_string()
			} else {
				format!("{title}: {description}")
			}
		}
		None => http::first_words(body, 200),
	}
}

/// A registry's answer as a person reads it. Empty when the answer is of no class this knows.
fn card(value: &Value) -> String {
	let text = |key: &str| value[key].as_str().unwrap_or("").trim();
	let list = |key: &str| -> Vec<String> {
		value[key]
			.as_array()
			.map(|items| {
				items
					.iter()
					.filter_map(|item| item.as_str())
					.map(str::to_string)
					.collect()
			})
			.unwrap_or_default()
	};
	let mut out = String::new();
	let class = text("objectClassName");
	if class != "domain" && class != "ip network" && class != "autnum" {
		return out;
	}
	if class == "domain" {
		line(&mut out, "name", &text("ldhName").to_ascii_lowercase());
		line(&mut out, "handle", text("handle"));
		joined(&mut out, "status", &list("status"));
		let events: Vec<String> = value["events"]
			.as_array()
			.into_iter()
			.flatten()
			.filter_map(|event| {
				let action = event["eventAction"].as_str()?;
				Some(match date_of(event["eventDate"].as_str().unwrap_or("")) {
					Some(date) => format!("{} {date}", short(action)),
					None => short(action).to_string(),
				})
			})
			.collect();
		joined(&mut out, "dates", &events);
		let dnssec = value["secureDNS"]["delegationSigned"].as_bool();
		if let Some(signed) = dnssec {
			out.push_str(&format!(
				"dnssec: {}\n",
				if signed { "signed" } else { "not signed" }
			));
		}
		let servers: Vec<String> = value["nameservers"]
			.as_array()
			.into_iter()
			.flatten()
			.filter_map(|server| server["ldhName"].as_str())
			.map(|server| server.to_ascii_lowercase())
			.collect();
		joined(&mut out, "name servers", &servers);
	} else if class == "ip network" {
		let cidr: Vec<String> = value["cidr0_cidrs"]
			.as_array()
			.into_iter()
			.flatten()
			.filter_map(|block| {
				let prefix = block["v4prefix"]
					.as_str()
					.or_else(|| block["v6prefix"].as_str())?;
				Some(format!("{prefix}/{}", block["length"]))
			})
			.collect();
		let range = format!(
			"{} - {}{}",
			text("startAddress"),
			text("endAddress"),
			if cidr.is_empty() {
				String::new()
			} else {
				format!(" · {}", cidr.join(", "))
			}
		);
		line(&mut out, "network", &range);
		line(&mut out, "handle", text("handle"));
		facts(
			&mut out,
			&[
				("name", text("name")),
				("type", text("type")),
				("country", text("country")),
			],
		);
		line(&mut out, "parent", text("parentHandle"));
		joined(&mut out, "status", &list("status"));
	} else {
		let (first, last) = (scalar(value, "startAutnum"), scalar(value, "endAutnum"));
		line(
			&mut out,
			"autnum",
			&if first == last {
				first.to_string()
			} else {
				format!("{first} - {last}")
			},
		);
		line(&mut out, "handle", text("handle"));
		facts(
			&mut out,
			&[
				("name", text("name")),
				("type", text("type")),
				("country", text("country")),
			],
		);
		joined(&mut out, "status", &list("status"));
	}
	let mut who = Vec::new();
	let mut printed = Vec::new();
	who_is(value["entities"].as_array(), &mut who, &mut printed);
	for entry in who {
		out.push_str(&entry);
		out.push('\n');
	}
	for remark in value["remarks"].as_array().into_iter().flatten().take(3) {
		let title = remark["title"].as_str().unwrap_or("").trim();
		let description = remark["description"]
			.as_array()
			.map(|parts| {
				parts
					.iter()
					.filter_map(|part| part.as_str())
					.collect::<Vec<_>>()
					.join(" ")
			})
			.unwrap_or_default();
		let description = description.split_whitespace().collect::<Vec<_>>().join(" ");
		if description.is_empty() {
			continue;
		}
		if title.is_empty() {
			out.push_str(&format!("remark: {}\n", cut(&description, 300)));
		} else {
			out.push_str(&format!("remark {title}: {}\n", cut(&description, 300)));
		}
	}
	out
}

/// What an answer holds at `key`, be it a word or a number.
fn scalar(value: &Value, key: &str) -> String {
	match &value[key] {
		Value::String(found) => found.trim().to_string(),
		Value::Number(found) => found.to_string(),
		_ => String::new(),
	}
}

/// An event as a person names it.
fn short(action: &str) -> &str {
	match action {
		"registration" => "registered",
		"expiration" => "expires",
		"last changed" => "changed",
		"last update of RDAP database" | "last update of database" => "registry updated",
		"deletion" => "deleted",
		"transfer" => "transferred",
		"reactivation" => "reactivated",
		_ => action,
	}
}

/// `name: value`, when there is a value.
fn line(out: &mut String, name: &str, value: &str) {
	if !value.is_empty() {
		out.push_str(&format!("{name}: {value}\n"));
	}
}

/// `name: a, b, c`, when there is anything to join.
fn joined(out: &mut String, name: &str, values: &[String]) {
	if !values.is_empty() {
		out.push_str(&format!("{name}: {}\n", values.join(", ")));
	}
}

/// What a network or a number is, as one line of `name · type · country`, for the parts it has.
fn facts(out: &mut String, parts: &[(&str, &str)]) {
	let said: Vec<String> = parts
		.iter()
		.filter(|(_, value)| !value.is_empty())
		.map(|(name, value)| format!("{name}: {value}"))
		.collect();
	if !said.is_empty() {
		out.push_str(&said.join(" · "));
		out.push('\n');
	}
}

/// Who is named in the answer, one line each: a role, a name, a handle, and how to reach it.
/// A registry names the same holder twice, once with both of its roles and once in full: the
/// second is not said again, and what it holds is still walked.
fn who_is(entities: Option<&Vec<Value>>, out: &mut Vec<String>, printed: &mut Vec<String>) {
	for entity in entities.into_iter().flatten() {
		if out.len() == 8 {
			break;
		}
		let roles: Vec<&str> = entity["roles"]
			.as_array()
			.map(|roles| roles.iter().filter_map(Value::as_str).collect::<Vec<_>>())
			.unwrap_or_default();
		let handle = entity["handle"].as_str().unwrap_or("");
		let name = vcard(entity, "fn")
			.or_else(|| vcard(entity, "org"))
			.unwrap_or_default();
		let again = !handle.is_empty() && printed.iter().any(|one| one == handle);
		if again || (name.is_empty() && handle.is_empty()) {
			who_is(entity["entities"].as_array(), out, printed);
			continue;
		}
		if !handle.is_empty() {
			printed.push(handle.to_string());
		}
		let mut said = format!("{}: {name}", roles.join("/"));
		if !handle.is_empty() {
			said.push_str(&format!(" ({handle})"));
		}
		if let Some(id) = entity["publicIds"]
			.as_array()
			.into_iter()
			.flatten()
			.find(|id| {
				id["type"]
					.as_str()
					.is_some_and(|kind| kind.contains("Registrar"))
			})
			&& let Some(number) = id["identifier"].as_str()
		{
			said.push_str(&format!(" · IANA ID {number}"));
		}
		if let Some(email) = vcard(entity, "email").filter(|email| !email.is_empty()) {
			said.push_str(&format!(" <{email}>"));
		}
		if let Some(address) = vcard(entity, "adr").filter(|address| !address.is_empty()) {
			said.push_str(&format!(" · {}", cut(&address, 120)));
		}
		out.push(said);
		who_is(entity["entities"].as_array(), out, printed);
	}
}

/// One property of an entity's card: its name, its mail, its number or its address.
fn vcard(entity: &Value, name: &str) -> Option<String> {
	let property = entity["vcardArray"][1]
		.as_array()?
		.iter()
		.find(|property| property[0] == name)?;
	match name {
		"adr" => {
			// A card's address is a box, an extension, a street, a town, a region, a code and a
			// country; the first two are usually empty.
			let mut parts: Vec<String> = property[3]
				.as_array()
				.map(|value| {
					value
						.iter()
						.skip(2)
						.filter_map(Value::as_str)
						.filter(|part| !part.is_empty())
						.map(str::to_string)
						.collect()
				})
				.unwrap_or_default();
			if parts.is_empty() {
				parts = property[1]["label"]
					.as_str()
					.unwrap_or("")
					.lines()
					.map(str::trim)
					.filter(|part| !part.is_empty())
					.map(str::to_string)
					.collect();
			}
			// An address that begins with the name says it twice.
			if let Some(first) = parts.first()
				&& vcard(entity, "fn").is_some_and(|name| first == &name)
			{
				parts.remove(0);
			}
			Some(parts.join(", ")).filter(|found| !found.is_empty())
		}
		"tel" => property[3]
			.as_str()
			.map(|number| number.trim_start_matches("tel:").to_string()),
		_ => property[3].as_str().map(str::to_string),
	}
}

// ---------------------------------------------------------------------------------------
// cert_history
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct CertHistoryArgs {
	/// A domain such as `example.com`. Its subdomains are included.
	pub domain: String,
	/// The most issuances to show: 20 unless asked, 100 at most.
	#[serde(default)]
	pub limit: Option<usize>,
}

pub struct CertHistory;

impl Tool for CertHistory {
	const NAME: &'static str = "cert_history";
	type Error = ToolExecutionError;
	type Args = CertHistoryArgs;
	type Output = String;

	fn description(&self) -> String {
		"The certificates logged for a domain, with its subdomains, from Cert Spotter's read of the certificate logs: when each was issued and ends, the names on it, who issued it. A name on a certificate is a name someone asked a CA to sign."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["domain"],"properties":{
			"domain":{"type":"string","description":"A domain such as example.com; its subdomains are included"},
			"limit":{"type":"integer","description":"The most issuances to show (default 20, max 100)"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		cert_history_in(&args, &Endpoints::live()).await
	}
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Issuance {
	#[serde(default)]
	dns_names: Vec<String>,
	#[serde(default)]
	issuer: Option<Issuer>,
	#[serde(default)]
	not_before: String,
	#[serde(default)]
	not_after: String,
	#[serde(default)]
	revoked: Option<bool>,
	#[serde(default)]
	cert_sha256: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Issuer {
	#[serde(default)]
	friendly_name: String,
	#[serde(default)]
	name: String,
}

impl Issuer {
	/// Its name as the log gives it: a friendly one, else the common name of its own.
	fn shown(&self) -> String {
		if !self.friendly_name.is_empty() {
			return cut(&self.friendly_name, 48);
		}
		let common = self
			.name
			.split(',')
			.find_map(|part| part.trim().strip_prefix("CN="))
			.unwrap_or("");
		cut(common, 48)
	}
}

pub(crate) async fn cert_history_in(
	args: &CertHistoryArgs,
	endpoints: &Endpoints,
) -> Result<String, ToolExecutionError> {
	let domain = domain(&args.domain)?;
	let mut url = under(&endpoints.certspotter, "")?;
	url.query_pairs_mut()
		.append_pair("domain", &domain)
		.append_pair("include_subdomains", "true")
		.append_pair("expand", "dns_names")
		.append_pair("expand", "issuer");
	let answer = http::get(&url, "application/json", &[]).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	if answer.truncated {
		return Err(ToolExecutionError::other(format!(
			"Cert Spotter's answer for {domain} was longer than the {} MiB this tool reads: the name has more \
						 issuances than one answer holds",
			http::CAP / (1024 * 1024)
		)));
	}
	let value = http::json(&answer)?;
	let mut issuances: Vec<Issuance> = serde_json::from_value(value).map_err(|error| {
		ToolExecutionError::other(format!("the answer is not Cert Spotter's shape: {error}"))
	})?;
	// The log gives them oldest first; a reader wants the newest.
	issuances.sort_by(|a, b| b.not_before.cmp(&a.not_before));
	let total = issuances.len();
	let shown = args.limit.unwrap_or(DEFAULT_ISSUANCES).min(MAX_ISSUANCES);
	let mut out = format!(
		"cert_history: {domain} · Cert Spotter · asked {} · {total} issuance(s), newest first, {} shown\n",
		now(),
		total.min(shown)
	);
	if total == 0 {
		out.push_str("no issuance is logged for this name in the logs Cert Spotter reads\n");
	} else {
		let mut names: Vec<String> = Vec::new();
		let mut issuers: Vec<(String, usize)> = Vec::new();
		let mut revoked = 0usize;
		for issuance in &issuances {
			for name in &issuance.dns_names {
				if names.len() < NAMES_SHOWN && !names.contains(name) {
					names.push(name.clone());
				}
			}
			if issuance.revoked == Some(true) {
				revoked += 1;
			}
			let issuer = issuance
				.issuer
				.as_ref()
				.map(Issuer::shown)
				.unwrap_or_default();
			match issuers.iter_mut().find(|(found, _)| *found == issuer) {
				Some((_, count)) => *count += 1,
				None => issuers.push((issuer, 1)),
			}
		}
		issuers.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
		joined(&mut out, "names", &names);
		let said: Vec<String> = issuers
			.iter()
			.take(ISSUERS_SHOWN)
			.map(|(issuer, count)| {
				format!(
					"{} ({count})",
					if issuer.is_empty() {
						"(issuer not named)"
					} else {
						issuer
					}
				)
			})
			.collect();
		joined(&mut out, "issuers", &said);
		let latest = issuances[0].not_before.as_str();
		let first = issuances[total - 1].not_before.as_str();
		out.push_str(&format!(
			"first not_before {} · latest not_before {} · revoked: {revoked}\n",
			date_of(first).unwrap_or(""),
			date_of(latest).unwrap_or("")
		));
		for (at, issuance) in issuances.iter().take(shown).enumerate() {
			let mut named: Vec<&str> = Vec::new();
			for name in &issuance.dns_names {
				if named.len() == 6 {
					named.push("+more");
					break;
				}
				named.push(name);
			}
			out.push_str(&format!(
				"{}. {} → {}  {}  {}  {}  sha256 {}\n",
				at + 1,
				date_of(&issuance.not_before).unwrap_or(""),
				date_of(&issuance.not_after).unwrap_or(""),
				if issuance.revoked == Some(true) {
					"revoked"
				} else {
					"ok"
				},
				named.join(", "),
				issuance
					.issuer
					.as_ref()
					.map(Issuer::shown)
					.unwrap_or_default(),
				cut(&issuance.cert_sha256, 16)
			));
		}
		if total > shown {
			out.push_str(&format!(
				"[... {} earlier issuance(s) not shown; ask with a larger limit]\n",
				total - shown
			));
		}
	}
	out.push_str(&format!("url: {url}\n"));
	out.push_str(
		"a name in a certificate is a name someone asked a CA to sign; it does not say who runs the host\n",
	);
	Ok(out)
}

// ---------------------------------------------------------------------------------------
// host_profile
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct HostProfileArgs {
	pub ip: String,
}

pub struct HostProfile;

impl Tool for HostProfile {
	const NAME: &'static str = "host_profile";
	type Error = ToolExecutionError;
	type Args = HostProfileArgs;
	type Output = String;

	fn description(&self) -> String {
		"What is published about an IP address: the network it is in and who announces it (RIPEstat), and the ports, host names, vulnerabilities and tags Shodan's scanners have heard of it (InternetDB). It reads what scanners recorded; it does not scan the host."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["ip"],"properties":{
			"ip":{"type":"string","description":"An IPv4 or IPv6 address"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		host_profile_in(&args, &Endpoints::live()).await
	}
}

/// What the scanners have heard of an address.
#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct Scan {
	#[serde(default)]
	pub(super) hostnames: Vec<String>,
	#[serde(default)]
	pub(super) ports: Vec<u16>,
	#[serde(default)]
	pub(super) vulns: Vec<String>,
	#[serde(default)]
	pub(super) cpes: Vec<String>,
	#[serde(default)]
	pub(super) tags: Vec<String>,
}

impl Scan {
	/// What it holds, as one line that says nothing of what is not there.
	pub(super) fn said(&self) -> String {
		let ports: Vec<String> = self.ports.iter().map(u16::to_string).collect();
		let named = |list: &[String], none: &str| {
			if list.is_empty() {
				none.to_string()
			} else {
				list.join(", ")
			}
		};
		format!(
			"ports {} · host names {} · vulnerabilities named: {} · tags {}",
			named(&ports, "none on record"),
			named(&self.hostnames, "none"),
			named(&self.vulns, "none"),
			named(&self.tags, "none")
		)
	}
}

/// Shodan InternetDB's record of an address. `Ok(None)` when its scans have heard nothing of it.
pub(super) async fn internetdb(
	ip: &IpAddr,
	endpoints: &Endpoints,
) -> Result<Option<Scan>, ToolExecutionError> {
	let url = under(&endpoints.internetdb, &format!("/{ip}"))?;
	let answer = http::get(&url, "application/json", &[]).await?;
	if answer.status == 404 {
		return Ok(None);
	}
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	let scan = http::json(&answer).and_then(|value| {
		serde_json::from_value::<Scan>(value).map_err(|error| {
			ToolExecutionError::other(format!("the answer is not InternetDB's shape: {error}"))
		})
	});
	Ok(Some(scan?))
}

/// The network an address is in, as RIPEstat announces it.
#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct Network {
	#[serde(default)]
	resource: String,
	#[serde(default)]
	announced: Option<bool>,
	#[serde(default)]
	asns: Vec<Asn>,
	#[serde(default)]
	block: Option<Block>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct Asn {
	asn: u64,
	#[serde(default)]
	holder: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Block {
	#[serde(default)]
	resource: String,
	#[serde(default)]
	desc: String,
}

pub(super) async fn network(
	ip: &IpAddr,
	endpoints: &Endpoints,
) -> Result<Network, ToolExecutionError> {
	let mut url = under(&endpoints.ripestat, "")?;
	url.query_pairs_mut()
		.append_pair("resource", &ip.to_string());
	let answer = http::get(&url, "application/json", &[]).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	let value = http::json(&answer)?;
	serde_json::from_value::<Network>(value["data"].clone()).map_err(|error| {
		ToolExecutionError::other(format!("the answer is not RIPEstat's shape: {error}"))
	})
}

/// The network as two lines: what it is, and who announces it.
fn network_lines(network: &Network) -> String {
	let mut out = String::new();
	let mut said = vec![network.resource.clone()];
	if let Some(announced) = network.announced {
		said.push(format!(
			"announced: {}",
			if announced { "yes" } else { "no" }
		));
	}
	if let Some(block) = &network.block
		&& !block.resource.is_empty()
	{
		// The registry's description is a paragraph; its first clause says what the block is.
		let first = block.desc.split(';').next().unwrap_or("").trim();
		// `Documentation (TEST-NET-3) (according to [RFC 5737]): what it is comes before the aside.`
		let described = first
			.split_once(") (")
			.map_or(first.to_string(), |(head, _)| format!("{head})"));
		said.push(format!(
			"block {}{}",
			block.resource,
			if described.is_empty() {
				String::new()
			} else {
				format!(", {described}")
			}
		));
	}
	out.push_str(&format!("network: {}\n", said.join(" · ")));
	if network.asns.is_empty() {
		if network.announced == Some(false) {
			out.push_str("origin: none, the address is not announced\n");
		}
	} else {
		let origins: Vec<String> = network
			.asns
			.iter()
			.map(|asn| {
				format!(
					"AS{}{}",
					asn.asn,
					if asn.holder.is_empty() {
						String::new()
					} else {
						format!(" {}", cut(&asn.holder, 80))
					}
				)
			})
			.collect();
		out.push_str(&format!("origin: {}\n", origins.join("; ")));
	}
	out
}

pub(crate) async fn host_profile_in(
	args: &HostProfileArgs,
	endpoints: &Endpoints,
) -> Result<String, ToolExecutionError> {
	let ip: IpAddr = args
		.ip
		.trim()
		.parse()
		.map_err(|_| ToolExecutionError::other("ip must be an IPv4 or IPv6 address"))?;
	let (scan, network) =
		future::join(internetdb(&ip, endpoints), network(&ip, endpoints)).await;
	// When neither answered, the call fails with both reasons; one that answered still speaks.
	let (scan, network) = match (scan, network) {
		(Err(scan), Err(network)) => {
			return Err(ToolExecutionError::other(format!(
				"neither source answered: {scan}; {network}"
			)));
		}
		(scan, network) => (scan, network),
	};
	let mut out = format!(
		"host_profile: {ip} · Shodan InternetDB and RIPEstat · asked {} · what scanners heard, not a scan of this run\n",
		now()
	);
	match network {
		Ok(network) => out.push_str(&network_lines(&network)),
		Err(said) => out.push_str(&format!("network: RIPEstat did not answer: {said}\n")),
	}
	match scan {
		Ok(Some(scan)) => {
			let ports: Vec<String> = scan.ports.iter().map(u16::to_string).collect();
			joined(&mut out, "ports", &ports);
			joined(&mut out, "host names", &scan.hostnames);
			if scan.vulns.is_empty() {
				out.push_str("vulnerabilities: none named\n");
			} else {
				joined(&mut out, "vulnerabilities", &scan.vulns);
			}
			joined(&mut out, "cpe", &scan.cpes);
			joined(&mut out, "tags", &scan.tags);
		}
		Ok(None) => out.push_str(
			"ports: none on record, and no vulnerabilities named: the scans have not heard this address\n",
		),
		Err(said) => out.push_str(&format!(
			"scan: Shodan InternetDB did not answer: {said}\n"
		)),
	}
	out.push_str(&format!(
		"urls: {}/{ip} · {}?resource={ip}\n",
		endpoints.internetdb.trim_end_matches('/'),
		endpoints.ripestat
	));
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::http::standin::{self, Route, Seen};

	const DOMAIN: &str = r#"{"objectClassName":"domain","handle":"2336799_DOMAIN_COM-VRSN","ldhName":"EXAMPLE.COM","status":["client delete prohibited","client transfer prohibited"],"entities":[{"objectClassName":"entity","handle":"376","roles":["registrar"],"publicIds":[{"type":"IANA Registrar ID","identifier":"376"}],"vcardArray":["vcard",[["version",{},"text","4.0"],["fn",{},"text","RESERVED-Internet Assigned Numbers Authority"]]],"entities":[{"objectClassName":"entity","roles":["abuse"],"vcardArray":["vcard",[["fn",{},"text",""],["email",{},"text",""]]]}]}],"events":[{"eventAction":"registration","eventDate":"1995-08-14T04:00:00Z"},{"eventAction":"expiration","eventDate":"2027-08-13T04:00:00Z"},{"eventAction":"last changed","eventDate":"2026-08-14T08:01:43Z"},{"eventAction":"last update of RDAP database","eventDate":"2026-12-05T18:54:58Z"}],"secureDNS":{"delegationSigned":true},"nameservers":[{"objectClassName":"nameserver","ldhName":"ELLIOTT.NS.CLOUDFLARE.COM"},{"objectClassName":"nameserver","ldhName":"HERA.NS.CLOUDFLARE.COM"}]}"#;

	const NETWORK: &str = r#"{"objectClassName":"ip network","handle":"NET-8-8-8-0-2","startAddress":"8.8.8.0","endAddress":"8.8.8.255","ipVersion":"v4","name":"GOGL","type":"DIRECT ALLOCATION","parentHandle":"NET-8-0-0-0-1","status":["active"],"cidr0_cidrs":[{"v4prefix":"8.8.8.0","length":24}],"entities":[{"handle":"GOGL","roles":["registrant"],"vcardArray":["vcard",[["version",{},"text","4.0"],["fn",{},"text","Google LLC"]]],"entities":[{"handle":"ABUSE5250-ARIN","roles":["abuse"],"vcardArray":["vcard",[["version",{},"text","4.0"],["fn",{},"text","Google LLC"],["email",{},"text","abuse@google.com"],["adr",{"label":"1600 Amphitheatre\nParkway\nMountain View\nCA\n94043\nUS"},"text",["","","1600 Amphitheatre Parkway","Mountain View","CA","94043","US"]]]]}]}],"remarks":[{"title":"Registration Comments","description":["Please note that the recommended way to file abuse complaints are located in the following links.","","To report abuse: https://www.google.com/contact/"]}],"links":[{"rel":"self","href":"https://rdap.arin.net/registry/ip/8.8.8.8"}]}"#;

	const AUTNUM: &str = r#"{"objectClassName":"autnum","handle":"AS15169","startAutnum":15169,"endAutnum":15169,"name":"GOOGLE","type":"Direct Allocation","country":"US","status":["active"],"entities":[{"handle":"GOGL","roles":["registrant"],"vcardArray":["vcard",[["version",{},"text","4.0"],["fn",{},"text","Google LLC"]]]}]}"#;

	const CERTS: &str = r#"[
{"id":"17232708246","tbs_sha256":"93758dd5","cert_sha256":"4ee441f6946d02e1971d1a40177a1982105f4299046c4338a9bb16f5fa1ce192","dns_names":["*.example.com","example.com"],"pubkey_sha256":"48613e13","not_before":"2026-09-17T00:00:00Z","not_after":"2026-12-13T21:47:42Z","revoked":false,"issuer":{"friendly_name":"SSL.com","name":"C=US, O=SSL Corporation, CN=Cloudflare TLS Issuing RSA CA 3"}},
{"id":"17383412688","tbs_sha256":"b93c1387","cert_sha256":"56a7acf53c6fb22f50afb016b1b0fb59a9fe2b3524b1aa869f36d8e7ddb0eaad","dns_names":["example.com"],"pubkey_sha256":"3caa3576","not_before":"2026-10-20T00:00:00Z","not_after":"2027-01-18T23:59:59Z","revoked":true,"issuer":{"friendly_name":"Let's Encrypt"}},
{"id":"17433287100","tbs_sha256":"045a5fd4","cert_sha256":"4ec2d2ad14563fec16af62c6e1959fe7351b6559962d82c87de8eff5dee8d665","dns_names":["*.example.com","example.com","dev.example.com"],"pubkey_sha256":"3116c9c5","not_before":"2026-11-24T12:00:00Z","not_after":"2027-02-22T12:00:00Z","issuer":{"name":"C=US, O=Example CA, CN=Example Issuing CA 1"}}
]"#;

	const SCAN: &str = r#"{"cpes":["cpe:/a:google:dns"],"hostnames":["dns.google","weihnachtsgruss.axpo.com"],"ip":"8.8.8.8","ports":[53,443],"tags":["pqc"],"vulns":[]}"#;

	const RIPE: &str = r#"{"messages":[],"status":"ok","data":{"is_less_specific":false,"announced":true,"asns":[{"asn":15169,"holder":"GOOGLE - Google LLC"}],"resource":"8.8.8.0/24","type":"prefix","block":{"resource":"8.0.0.0/8","desc":"Administered by ARIN","name":"IANA IPv4 Address Space Registry"}}}"#;

	const QUIET: &str = r#"{"messages":[],"status":"ok","data":{"announced":false,"asns":[],"resource":"203.0.113.7","type":"prefix","block":{"resource":"203.0.113.0/24","desc":"Documentation (TEST-NET-3) (according to [RFC 5737]; date of allocation: January 2010)","name":"IANA IPv4 Special Purpose Address Registry"}}}"#;

	/// The same stand-in as `url`, at another path.
	fn sibling(url: &str, path: &str) -> String {
		format!(
			"{}{path}",
			Url::parse(url).unwrap().origin().ascii_serialization()
		)
	}

	fn sources() -> (Endpoints, Seen) {
		let (base, seen) = standin::serve(vec![
			Route {
				location: Some("/verisign/domain/example.com".to_string()),
				..standin::route("/domain/example.com", 302, "application/rdap+json", "")
			},
			standin::route(
				"/verisign/domain/example.com",
				200,
				"application/rdap+json",
				DOMAIN,
			),
			standin::route(
				"/domain/none.example",
				404,
				"application/rdap+json",
				r#"{"errorCode":404,"title":"Not Found","description":"No data found for <a>none.example</a>"}"#,
			),
			standin::route("/ip/8.8.8.8", 200, "application/rdap+json", NETWORK),
			standin::route("/ip/8.8.4.4", 503, "text/plain", "later"),
			standin::route("/autnum/15169", 200, "application/rdap+json", AUTNUM),
			standin::route("/issuances", 200, "application/json", CERTS),
			standin::route("/issuances-empty", 200, "application/json", "[]"),
			standin::route(
				"/issuances-busy",
				429,
				"application/json",
				r#"{"error":"rate limited"}"#,
			),
			standin::route("/internetdb/8.8.8.8", 200, "application/json", SCAN),
			standin::route("/internetdb-down/8.8.4.4", 503, "text/plain", "later"),
			standin::route(
				"/internetdb/203.0.113.7",
				404,
				"application/json",
				r#"{"detail":"No information available"}"#,
			),
			standin::route("/ripe", 200, "application/json", RIPE),
			standin::route("/ripe-quiet", 200, "application/json", QUIET),
			standin::route("/ripe-down", 503, "text/plain", "later"),
		]);
		let endpoints = Endpoints {
			rdap: base.clone(),
			certspotter: format!("{base}/issuances"),
			internetdb: format!("{base}/internetdb"),
			ripestat: format!("{base}/ripe"),
			..Endpoints::live()
		};
		(endpoints, seen)
	}

	async fn says(result: Result<String, ToolExecutionError>) -> String {
		match result {
			Ok(found) => panic!("the call was followed: {found}"),
			Err(error) => error.to_string(),
		}
	}

	#[test]
	fn a_name_is_a_domain_an_address_or_a_number() {
		assert!(
			matches!(ask_of(" example.com "), Ok(Ask::Domain(name)) if name == "example.com")
		);
		assert!(matches!(ask_of("AS15169"), Ok(Ask::Autnum(15169))));
		assert!(matches!(ask_of("15169"), Ok(Ask::Autnum(15169))));
		assert!(matches!(ask_of("2001:db8::1"), Ok(Ask::Ip(ip)) if ip.is_ipv6()));
		for bad in ["", "a b.com", "https://example.com", "AS", "localhost"] {
			assert!(ask_of(bad).is_err(), "{bad}");
		}
	}

	#[tokio::test]
	async fn a_domain_is_read_through_the_registry_it_was_sent_to() {
		let (endpoints, seen) = sources();
		let args = RdapLookupArgs {
			name: "example.com".to_string(),
		};
		let found = rdap_lookup_in(&args, &endpoints).await.unwrap();
		assert!(
			found.starts_with("rdap_lookup: domain example.com · asked 127.0.0.1 · "),
			"{found}"
		);
		assert!(
			found.contains(
				"name: example.com\nhandle: 2336799_DOMAIN_COM-VRSN\nstatus: client delete prohibited, client transfer prohibited\n"
			),
			"{found}"
		);
		assert!(
			found.contains(
				"dates: registered 1995-08-14, expires 2027-08-13, changed 2026-08-14, registry updated 2026-12-05\n"
			),
			"{found}"
		);
		assert!(
			found.contains(
				"dnssec: signed\nname servers: elliott.ns.cloudflare.com, hera.ns.cloudflare.com\n"
			),
			"{found}"
		);
		// An entity with nothing in it is left out; a nested one is read.
		assert_eq!(found.matches("registrar:").count(), 1, "{found}");
		assert!(
			found.contains(
				"registrar: RESERVED-Internet Assigned Numbers Authority (376) · IANA ID 376\n"
			),
			"{found}"
		);
		assert!(
			found.contains("record: http://127.0.0.1:")
				&& found.ends_with("/verisign/domain/example.com\n"),
			"{found}"
		);
		// The redirect was followed to the registry.
		let asked = seen.lock().unwrap().clone();
		assert!(
			asked[0].starts_with("GET /domain/example.com HTTP/1.1 | "),
			"{asked:?}"
		);
		assert!(
			asked[1].starts_with("GET /verisign/domain/example.com HTTP/1.1 | "),
			"{asked:?}"
		);
	}

	#[tokio::test]
	async fn a_network_and_a_number_show_who_holds_them() {
		let (endpoints, _) = sources();
		let found = rdap_lookup_in(
			&RdapLookupArgs {
				name: "8.8.8.8".to_string(),
			},
			&endpoints,
		)
		.await
		.unwrap();
		assert!(
			found.contains("network: 8.8.8.0 - 8.8.8.255 · 8.8.8.0/24\nhandle: NET-8-8-8-0-2\nname: GOGL · type: DIRECT ALLOCATION\nparent: NET-8-0-0-0-1\nstatus: active\n"),
			"{found}"
		);
		assert!(
			found.contains("registrant: Google LLC (GOGL)\nabuse: Google LLC (ABUSE5250-ARIN) <abuse@google.com> · 1600 Amphitheatre Parkway, Mountain View, CA, 94043, US\n"),
			"{found}"
		);
		assert!(
			found.contains(
				"remark Registration Comments: Please note that the recommended way"
			),
			"{found}"
		);

		let found = rdap_lookup_in(
			&RdapLookupArgs {
				name: "AS15169".to_string(),
			},
			&endpoints,
		)
		.await
		.unwrap();
		assert!(
			found.contains(
				"rdap_lookup: autnum AS15169 · asked 127.0.0.1 · "
			) && found.contains("autnum: 15169\nhandle: AS15169\nname: GOOGLE · type: Direct Allocation · country: US\nstatus: active\nregistrant: Google LLC (GOGL)\n"),
			"{found}"
		);
	}

	#[tokio::test]
	async fn a_registry_without_a_record_says_so_and_a_refusal_is_an_error() {
		let (endpoints, seen) = sources();
		let found = rdap_lookup_in(
			&RdapLookupArgs {
				name: "none.example".to_string(),
			},
			&endpoints,
		)
		.await
		.unwrap();
		assert!(
			found.contains("no record: Not Found: No data found for none.example\n"),
			"{found}"
		);
		// A path that is not routed answers a 404 with plain words: still an absence.
		let found = rdap_lookup_in(
			&RdapLookupArgs {
				name: "example.org".to_string(),
			},
			&endpoints,
		)
		.await
		.unwrap();
		assert!(found.contains("no record: nothing here\n"), "{found}");
		// Anything else is a refusal, with its status.
		let said = says(
			rdap_lookup_in(
				&RdapLookupArgs {
					name: "8.8.4.4".to_string(),
				},
				&endpoints,
			)
			.await,
		)
		.await;
		assert!(said.contains("127.0.0.1 answered 503: later"), "{said}");

		let mut busy = endpoints.clone();
		busy.certspotter = sibling(&endpoints.certspotter, "/issuances-busy");
		let said = says(
			cert_history_in(
				&CertHistoryArgs {
					domain: "example.com".to_string(),
					limit: None,
				},
				&busy,
			)
			.await,
		)
		.await;
		assert!(
			said.contains("127.0.0.1 answered 429 (the source is limiting"),
			"{said}"
		);
		assert_eq!(seen.lock().unwrap().len(), 4);
	}

	#[tokio::test]
	async fn issuances_are_shown_newest_first_with_the_names_and_issuers_counted() {
		let (endpoints, seen) = sources();
		let found = cert_history_in(
			&CertHistoryArgs {
				domain: "EXAMPLE.com".to_string(),
				limit: None,
			},
			&endpoints,
		)
		.await
		.unwrap();
		assert!(
			found.starts_with("cert_history: example.com · Cert Spotter · asked 20")
				&& found.contains(" · 3 issuance(s), newest first, 3 shown\n"),
			"{found}"
		);
		assert!(
			found.contains("names: *.example.com, example.com, dev.example.com\n"),
			"{found}"
		);
		assert!(
			found.contains(
				"issuers: Example Issuing CA 1 (1), Let's Encrypt (1), SSL.com (1)\nfirst not_before 2026-09-17 · latest not_before 2026-11-24 · revoked: 1\n"
			),
			"{found}"
		);
		assert!(
			found.contains(
				"1. 2026-11-24 → 2027-02-22  ok  *.example.com, example.com, dev.example.com  Example Issuing CA 1  sha256 4ec2d2ad14563fec…\n2. 2026-10-20 → 2027-01-18  revoked  example.com  Let's Encrypt  sha256 56a7acf53c6fb22f…\n"
			),
			"{found}"
		);
		assert!(
			found.contains("\nurl: http://127.0.0.1:")
				&& found.contains(
					"/issuances?domain=example.com&include_subdomains=true&expand=dns_names&expand=issuer\n"
				),
			"{found}"
		);
		// Fewer than there are: the rest is counted.
		let found = cert_history_in(
			&CertHistoryArgs {
				domain: "example.com".to_string(),
				limit: Some(1),
			},
			&endpoints,
		)
		.await
		.unwrap();
		assert!(
			found.contains("[... 2 earlier issuance(s) not shown; ask with a larger limit]\n"),
			"{found}"
		);
		// None at all is an answer, not an error.
		let mut empty = endpoints.clone();
		empty.certspotter = sibling(&endpoints.certspotter, "/issuances-empty");
		let found = cert_history_in(
			&CertHistoryArgs {
				domain: "example.com".to_string(),
				limit: None,
			},
			&empty,
		)
		.await
		.unwrap();
		assert!(
			found.contains(
				"0 issuance(s), newest first, 0 shown\nno issuance is logged for this name"
			),
			"{found}"
		);
		assert_eq!(seen.lock().unwrap().len(), 3);
	}

	#[tokio::test]
	async fn an_address_is_read_from_the_registry_and_from_what_the_scanners_heard() {
		let (endpoints, _) = sources();
		let found = host_profile_in(
			&HostProfileArgs {
				ip: "8.8.8.8".to_string(),
			},
			&endpoints,
		)
		.await
		.unwrap();
		assert!(
			found.contains(
				"network: 8.8.8.0/24 · announced: yes · block 8.0.0.0/8, Administered by ARIN\norigin: AS15169 GOOGLE - Google LLC\nports: 53, 443\nhost names: dns.google, weihnachtsgruss.axpo.com\nvulnerabilities: none named\ncpe: cpe:/a:google:dns\ntags: pqc\nurls: http://127.0.0.1:"
			) && found.contains("/internetdb/8.8.8.8 · http://127.0.0.1:"),
			"{found}"
		);

		// An address the scanners have not heard of, in a block that is not announced.
		let mut quiet = endpoints.clone();
		quiet.ripestat = sibling(&endpoints.ripestat, "/ripe-quiet");
		let found = host_profile_in(
			&HostProfileArgs {
				ip: "203.0.113.7".to_string(),
			},
			&quiet,
		)
		.await
		.unwrap();
		assert!(
			found.contains(
				"network: 203.0.113.7 · announced: no · block 203.0.113.0/24, Documentation (TEST-NET-3)\norigin: none, the address is not announced\nports: none on record, and no vulnerabilities named: the scans have not heard this address\n"
			),
			"{found}"
		);

		// One source down: the other still answers, and the answer says which did not.
		let mut down = endpoints.clone();
		down.ripestat = sibling(&endpoints.ripestat, "/ripe-down");
		let found = host_profile_in(
			&HostProfileArgs {
				ip: "8.8.8.8".to_string(),
			},
			&down,
		)
		.await
		.unwrap();
		assert!(
			found
				.contains("network: RIPEstat did not answer: 127.0.0.1 answered 503: later\n")
				&& found.contains("ports: 53, 443\n"),
			"{found}"
		);
		// A scan with nothing on record is still an answer: the call speaks, and says which source did not.
		let found = host_profile_in(
			&HostProfileArgs {
				ip: "8.8.4.4".to_string(),
			},
			&down,
		)
		.await
		.unwrap();
		assert!(
			found
				.contains("network: RIPEstat did not answer: 127.0.0.1 answered 503: later\n")
				&& found.contains("ports: none on record"),
			"{found}"
		);
		// Neither answering is the one failure.
		let mut deaf = down;
		deaf.internetdb = sibling(&endpoints.internetdb, "/internetdb-down");
		let said = says(
			host_profile_in(
				&HostProfileArgs {
					ip: "8.8.4.4".to_string(),
				},
				&deaf,
			)
			.await,
		)
		.await;
		assert!(
			said.contains(
				"neither source answered: 127.0.0.1 answered 503: later; 127.0.0.1 answered 503: later"
			),
			"{said}"
		);
		let said = says(
			host_profile_in(
				&HostProfileArgs {
					ip: "8.8.8.8.256".to_string(),
				},
				&endpoints,
			)
			.await,
		)
		.await;
		assert!(
			said.contains("ip must be an IPv4 or IPv6 address"),
			"{said}"
		);
	}

	/// Live smoke, run by hand, with no key:
	/// `cargo test --locked -- --ignored live_`
	#[tokio::test]
	#[ignore = "makes real network requests"]
	async fn live_lookups_without_a_key() {
		let endpoints = Endpoints::live();
		let said = |found: Result<String, ToolExecutionError>| {
			found.unwrap_or_else(|error| format!("(not answered) {error}"))
		};
		for name in ["example.com", "8.8.8.8", "AS15169"] {
			let args = RdapLookupArgs {
				name: name.to_string(),
			};
			eprintln!(
				"--- rdap {name}\n{}",
				said(rdap_lookup_in(&args, &endpoints).await)
			);
		}
		eprintln!(
			"--- certificates\n{}",
			said(
				cert_history_in(
					&CertHistoryArgs {
						domain: "example.com".to_string(),
						limit: Some(5),
					},
					&endpoints,
				)
				.await
			)
		);
		eprintln!(
			"--- host\n{}",
			said(
				host_profile_in(
					&HostProfileArgs {
						ip: "8.8.8.8".to_string(),
					},
					&endpoints,
				)
				.await
			)
		);
	}
}
