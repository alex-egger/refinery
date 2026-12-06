//! A record as NVD keeps it, rendered: the line on one, the products and the ranges its
//! configuration names, the references with their tags, and the whole record.

use serde_json::Value;

use super::nvd::published;
use crate::loop_v1::memory::date_of;
use crate::loop_v1::tools::{ioc::cvss, osint::cut, xml};

/// The English description's first line, on one line.
pub(super) fn described(cve: &Value, max: usize) -> String {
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
pub(super) fn brief(cve: &Value) -> String {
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
pub(super) fn cpe(criteria: &str) -> Option<(&str, &str)> {
	let parts: Vec<&str> = criteria.split(':').collect();
	(parts.first() == Some(&"cpe") && parts.len() >= 6).then(|| (parts[3], parts[4]))
}

/// The versions a match in NVD's configuration names: a range when it gives one.
pub(super) fn span(matched: &Value) -> String {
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
pub(super) fn record(cve: &Value) -> String {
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
