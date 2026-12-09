//! `rdap_lookup`: who a domain, an IP address or an AS number is registered to, from the
//! registries through rdap.org.

use refinery_base::tool_impl;
use std::net::IpAddr;

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Endpoints, domain, route_of, under};
use crate::{http, osint::cut, xml};
use refinery_memory::{date_of, now};

#[derive(Debug, Clone, Deserialize)]
pub struct RdapLookupArgs {
	/// A domain such as `example.com`, an IP address, or an AS number such as `AS15169`.
	pub name: String,
}

pub struct RdapLookup;

tool_impl! {
	RdapLookup {
		name: "rdap_lookup",
		args: RdapLookupArgs,
		description: "Who a domain, an IP address or an AS number is registered to, from the registries through rdap.org: a domain's registrar, dates and name servers; a network's range and registrant; the holder of an AS. Says which registry answered.",
		parameters: json!({"type":"object","required":["name"],"properties":{
					"name":{"type":"string","description":"A domain such as example.com, an IP address, or an AS number such as AS15169"}
				}}),
		call: args => rdap_lookup_in(&args, &Endpoints::live()).await,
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

pub async fn rdap_lookup_in(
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
pub(super) fn joined(out: &mut String, name: &str, values: &[String]) {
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

#[cfg(test)]
mod tests;
