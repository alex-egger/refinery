//! The bundle read once into a small index: every object of ATT&CK, with what points at what.

use std::{collections::HashMap, sync::LazyLock};

use regex::Regex;
use serde_json::Value;

use crate::loop_v1::tools::osint::cut;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
	Technique,
	Subtechnique,
	Software,
	Mitigation,
	Group,
	Campaign,
	Tactic,
}

impl Kind {
	pub(super) fn said(self) -> &'static str {
		match self {
			Self::Technique => "technique",
			Self::Subtechnique => "sub-technique",
			Self::Software => "software",
			Self::Mitigation => "mitigation",
			Self::Group => "group",
			Self::Campaign => "campaign",
			Self::Tactic => "tactic",
		}
	}
}

/// One object of ATT&CK, by the ID its site uses.
pub(super) struct Entry {
	pub(super) id: String,
	pub(super) name: String,
	pub(super) kind: Kind,
	pub(super) tactics: Vec<String>,
	pub(super) platforms: Vec<String>,
	/// Its description, plain and cut.
	pub(super) about: String,
	pub(super) aliases: Vec<String>,
	pub(super) version: String,
	pub(super) url: String,
	/// A sub-technique's technique, or what a revoked object was replaced by.
	pub(super) points_to: Option<usize>,
	/// A technique's mitigations.
	pub(super) mitigations: Vec<usize>,
	/// How many groups use a technique or a software; how many a group or a campaign uses.
	pub(super) uses: u32,
	pub(super) revoked: bool,
	pub(super) deprecated: bool,
	pub(super) first_seen: String,
	pub(super) last_seen: String,
}

/// The bundle, read once.
pub(super) struct Attack {
	pub(super) version: String,
	pub(super) modified: String,
	pub(super) entries: Vec<Entry>,
	pub(super) by_id: HashMap<String, usize>,
}

static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\([^)]*\)").unwrap());
static CITATION: LazyLock<Regex> =
	LazyLock::new(|| Regex::new(r"\(Citation:[^)]*\)").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?[a-zA-Z][^>]{0,40}>").unwrap());

/// A description as a reader wants it: links keep their label, citations go, and the rest is
/// cut at a sentence's end.
fn plain(text: &str, max: usize) -> String {
	let mut text = LINK.replace_all(text, "$1").into_owned();
	text = CITATION.replace_all(&text, "").into_owned();
	text = TAG.replace_all(&text, "").into_owned();
	let words: Vec<&str> = text.split_whitespace().collect();
	let joined = words.join(" ");
	if joined.chars().count() <= max {
		return joined;
	}
	let head: String = joined.chars().take(max).collect();
	if let Some(end) = head.rfind(". ") {
		head[..=end].to_string()
	} else {
		cut(&joined, max)
	}
}

/// Every object of the bundle's `objects` array, as a slice of the whole. The bundle is read
/// for its objects one at a time, so a file of 55 MB is never held as a tree.
pub(super) fn objects(bundle: &str) -> Result<Vec<&str>, String> {
	let at = bundle
		.find("\"objects\"")
		.ok_or("the bundle holds no objects")?;
	let rest = bundle[at + "\"objects\"".len()..].trim_start();
	let inside = rest
		.strip_prefix(':')
		.and_then(|rest| rest.trim_start().strip_prefix('['))
		.ok_or("the bundle's objects are not a list")?;
	let base = inside.as_bytes();
	let mut out = Vec::new();
	let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
	let (mut start, mut closed) = (None, false);
	for (at, &byte) in base.iter().enumerate() {
		if in_string {
			if escaped {
				escaped = false;
			} else if byte == b'\\' {
				escaped = true;
			} else if byte == b'"' {
				in_string = false;
			}
			continue;
		}
		match byte {
			b'"' => in_string = true,
			b'{' => {
				if depth == 0 {
					start = Some(at);
				}
				depth += 1;
			}
			b'}' => {
				depth = depth.saturating_sub(1);
				if depth == 0
					&& let Some(from) = start.take()
				{
					out.push(&inside[from..=at]);
				}
			}
			b']' if depth == 0 => {
				closed = true;
				break;
			}
			_ => {}
		}
	}
	// A download that was cut short is not read as if it were whole.
	if !closed {
		return Err("the bundle ends before its list of objects does".to_string());
	}
	Ok(out)
}

fn text_of(value: &Value, name: &str) -> String {
	value[name].as_str().unwrap_or_default().trim().to_string()
}

fn list_of(value: &Value, name: &str) -> Vec<String> {
	value[name]
		.as_array()
		.map(|items| {
			items
				.iter()
				.filter_map(Value::as_str)
				.map(str::to_string)
				.collect()
		})
		.unwrap_or_default()
}

/// The date part of a time, as the bundle writes it.
fn date_of(time: &str) -> String {
	time.chars().take(10).collect()
}

/// An object as ATT&CK's site names it, when it carries an ATT&CK ID.
fn entry_of(kind: &str, value: &Value) -> Option<Entry> {
	let reference = value["external_references"]
		.as_array()?
		.iter()
		.find(|reference| reference["source_name"] == "mitre-attack")?;
	let id = reference["external_id"].as_str()?.trim().to_string();
	if id.is_empty() {
		return None;
	}
	let url = reference["url"].as_str().unwrap_or_default().to_string();
	let kind = match kind {
		"attack-pattern" if value["x_mitre_is_subtechnique"] == Value::Bool(true) => {
			Kind::Subtechnique
		}
		"attack-pattern" => Kind::Technique,
		"malware" | "tool" => Kind::Software,
		"course-of-action" => Kind::Mitigation,
		"intrusion-set" => Kind::Group,
		"campaign" => Kind::Campaign,
		"x-mitre-tactic" => Kind::Tactic,
		_ => return None,
	};
	let tactics = value["kill_chain_phases"]
		.as_array()
		.map(|phases| {
			phases
				.iter()
				.filter_map(|phase| phase["phase_name"].as_str())
				.map(str::to_string)
				.collect::<Vec<_>>()
		})
		.unwrap_or_default();
	Some(Entry {
		name: text_of(value, "name"),
		kind,
		tactics: if kind == Kind::Tactic {
			list_of(value, "x_mitre_shortname")
		} else {
			tactics
		},
		platforms: list_of(value, "x_mitre_platforms"),
		about: plain(value["description"].as_str().unwrap_or_default(), 800),
		aliases: list_of(value, "aliases"),
		version: text_of(value, "x_mitre_version"),
		url,
		points_to: None,
		mitigations: Vec::new(),
		uses: 0,
		revoked: value["revoked"] == Value::Bool(true),
		deprecated: value["x_mitre_deprecated"] == Value::Bool(true),
		first_seen: date_of(value["first_seen"].as_str().unwrap_or_default()),
		last_seen: date_of(value["last_seen"].as_str().unwrap_or_default()),
		id,
	})
}

/// The bundle as a small index.
pub(super) fn attack(bundle: &str) -> Result<Attack, String> {
	let mut version = String::new();
	let mut modified = String::new();
	let mut entries: Vec<Entry> = Vec::new();
	let mut stix: HashMap<String, usize> = HashMap::new();
	// What points at what: a relationship's kind, its source and its target, by STIX ID.
	let mut links: Vec<(String, String, String)> = Vec::new();
	for slice in objects(bundle)? {
		let value: Value = serde_json::from_str(slice).map_err(|error| {
			format!("the bundle holds an object that is not JSON: {error}")
		})?;
		let kind = value["type"].as_str().unwrap_or_default();
		match kind {
			"relationship" => {
				let (source, target) =
					(text_of(&value, "source_ref"), text_of(&value, "target_ref"));
				if !source.is_empty() && !target.is_empty() {
					links.push((text_of(&value, "relationship_type"), source, target));
				}
			}
			"x-mitre-collection" => {
				version = text_of(&value, "x_mitre_version");
				modified = date_of(&text_of(&value, "modified"));
			}
			"attack-pattern" | "malware" | "tool" | "course-of-action" | "intrusion-set"
			| "campaign" | "x-mitre-tactic" => {
				if let Some(entry) = entry_of(kind, &value) {
					stix.insert(text_of(&value, "id"), entries.len());
					entries.push(entry);
				}
			}
			_ => {}
		}
	}
	for (kind, source, target) in links {
		let (Some(&from), Some(&to)) = (stix.get(source.as_str()), stix.get(target.as_str()))
		else {
			continue;
		};
		match kind.as_str() {
			"subtechnique-of" | "revoked-by" => entries[from].points_to = Some(to),
			"mitigates" => entries[to].mitigations.push(from),
			// A group's use of a technique or a software counts for both of them.
			"uses"
				if entries[from].kind == Kind::Group
					&& matches!(
						entries[to].kind,
						Kind::Technique | Kind::Subtechnique | Kind::Software
					) =>
			{
				entries[to].uses += 1;
				entries[from].uses += 1;
			}
			_ => {}
		}
	}
	for at in 0..entries.len() {
		if entries[at].kind == Kind::Subtechnique
			&& let Some(parent) = entries[at].points_to
		{
			// A sub-technique takes its technique's tactics.
			entries[at].tactics = entries[parent].tactics.clone();
		}
	}
	let by_id = entries
		.iter()
		.enumerate()
		.map(|(at, entry)| (entry.id.to_lowercase(), at))
		.collect();
	Ok(Attack {
		version,
		modified,
		entries,
		by_id,
	})
}
#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_description_loses_its_links_and_citations_and_stops_at_a_sentence() {
		assert_eq!(
			plain(
				"Adversaries may abuse [command](https://x.test/T1059) interpreters.(Citation: TechNet) They   are everywhere.",
				600
			),
			"Adversaries may abuse command interpreters. They are everywhere."
		);
		assert_eq!(
			plain(
				"Adversaries may abuse command interpreters. They are everywhere. And more.",
				70
			),
			"Adversaries may abuse command interpreters. They are everywhere."
		);
		assert_eq!(
			plain("no sentence end here at all", 20),
			"no sentence end here…"
		);
		assert_eq!(plain(" short ", 600), "short");
		assert_eq!(
			plain("Run <code>Start-Process</code> and <b>read</b> now.", 600),
			"Run Start-Process and read now."
		);
	}
}
