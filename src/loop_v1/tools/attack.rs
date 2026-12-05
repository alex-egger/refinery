//! `attack_lookup`: MITRE ATT&CK for Enterprise, from its STIX bundle.
//!
//! The bundle is 55 MB and changes by the release, not by the day. It is kept for a day under
//! the cache and read once into a small index for this process. ATT&CK describes behaviour; it
//! does not say who acted.

use std::{collections::HashMap, path::Path, sync::LazyLock};

use regex::Regex;
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	kept::{Kept, Spec, cache_dir},
	osint::cut,
	public_record::{limit_of, words_of},
};
use crate::loop_v1::memory::now;

/// The bundle, as MITRE publishes it on its data repository.
pub(crate) const BUNDLE: &str = "https://raw.githubusercontent.com/mitre-attack/attack-stix-data/master/enterprise-attack/enterprise-attack.json";

/// How the bundle is read: 55 MB, and it may take its time.
const READ: Spec = Spec {
	patience: std::time::Duration::from_secs(180),
	max: 96 * 1024 * 1024,
	accept: "application/json",
};

static KEPT: Kept<Attack> = Kept::new();

// ---------------------------------------------------------------------------------------
// The index
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
	Technique,
	Subtechnique,
	Software,
	Mitigation,
	Group,
	Campaign,
	Tactic,
}

impl Kind {
	fn said(self) -> &'static str {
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
struct Entry {
	id: String,
	name: String,
	kind: Kind,
	tactics: Vec<String>,
	platforms: Vec<String>,
	/// Its description, plain and cut.
	about: String,
	aliases: Vec<String>,
	version: String,
	url: String,
	/// A sub-technique's technique, or what a revoked object was replaced by.
	points_to: Option<usize>,
	/// A technique's mitigations.
	mitigations: Vec<usize>,
	/// How many groups use a technique or a software; how many a group or a campaign uses.
	uses: u32,
	revoked: bool,
	deprecated: bool,
	first_seen: String,
	last_seen: String,
}

/// The bundle, read once.
struct Attack {
	version: String,
	modified: String,
	entries: Vec<Entry>,
	by_id: HashMap<String, usize>,
}

static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\([^)]*\)").unwrap());
static CITATION: LazyLock<Regex> =
	LazyLock::new(|| Regex::new(r"\(Citation:[^)]*\)").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?[a-zA-Z][^>]{0,40}>").unwrap());
static ID: LazyLock<Regex> =
	LazyLock::new(|| Regex::new(r"^(TA|T|M|G|S|C)\d{4}(\.\d{3})?$").unwrap());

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
fn objects(bundle: &str) -> Result<Vec<&str>, String> {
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
fn attack(bundle: &str) -> Result<Attack, String> {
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

// ---------------------------------------------------------------------------------------
// The tool
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct AttackLookupArgs {
	/// An ATT&CK ID such as T1059.001, M1042, G0016, S0066, C0022 or TA0011; or words that a
	/// name or an alias must hold, all of them.
	pub query: String,
	/// Only techniques of this tactic, by its short name: execution, persistence,
	/// defense-evasion, credential-access.
	pub tactic: Option<String>,
	/// How many names, when words are given: 1 to 50, 10 by default.
	pub limit: Option<usize>,
}

/// How many of a list are named before the count says the rest.
const NAMED: usize = 12;

impl Attack {
	/// `{T1059.001} {PowerShell}`.
	fn named(&self, at: usize) -> String {
		format!("{} {}", self.entries[at].id, self.entries[at].name)
	}

	/// What an object is in ATT&CK's own terms: its technique, its tactics, its platforms.
	fn place(&self, at: usize, with_tactics: bool) -> String {
		let entry = &self.entries[at];
		let what = match (entry.kind, entry.points_to) {
			(Kind::Subtechnique, Some(parent)) => {
				format!("a sub-technique of {}", self.named(parent))
			}
			(kind, _) => kind.said().to_string(),
		};
		let scope = if with_tactics {
			self.scope(at)
		} else {
			String::new()
		};
		if scope.is_empty() {
			what
		} else {
			format!("{what} · {scope}")
		}
	}

	/// An object's tactics and platforms, as one line.
	fn scope(&self, at: usize) -> String {
		let entry = &self.entries[at];
		[
			(!entry.tactics.is_empty())
				.then(|| format!("tactics: {}", entry.tactics.join(", "))),
			(!entry.platforms.is_empty())
				.then(|| format!("platforms: {}", entry.platforms.join(", "))),
		]
		.into_iter()
		.flatten()
		.collect::<Vec<_>>()
		.join(" · ")
	}

	/// The answer for one object, by its ID.
	fn one(&self, at: usize, asked: &str) -> String {
		let entry = &self.entries[at];
		let mut out = format!(
			"attack_lookup: {} · {} · ATT&CK Enterprise {}, as of {} · asked {asked}\n",
			self.named(at),
			self.place(at, false),
			self.version,
			self.modified
		);
		if entry.revoked {
			match entry.points_to {
				Some(to) => {
					out.push_str(&format!("revoked: replaced by {}\n", self.named(to)))
				}
				None => out.push_str("revoked\n"),
			}
		}
		if entry.deprecated {
			out.push_str("deprecated: ATT&CK no longer maintains it\n");
		}
		let scope = self.scope(at);
		if !scope.is_empty() {
			out.push_str(&scope);
			out.push('\n');
		}
		if !entry.aliases.is_empty() {
			out.push_str(&format!("aliases: {}\n", entry.aliases.join(", ")));
		}
		if !entry.first_seen.is_empty() {
			out.push_str(&format!(
				"first seen {} · last seen {}\n",
				entry.first_seen, entry.last_seen
			));
		}
		if !entry.about.is_empty() {
			out.push_str(&entry.about);
			out.push('\n');
		}
		match entry.kind {
			Kind::Technique | Kind::Subtechnique | Kind::Software => {
				if !entry.mitigations.is_empty() {
					let named: Vec<String> = entry
						.mitigations
						.iter()
						.take(NAMED)
						.map(|&at| self.named(at))
						.collect();
					let more = entry.mitigations.len().saturating_sub(NAMED);
					out.push_str(&format!(
						"mitigations ({}): {}{}\n",
						entry.mitigations.len(),
						named.join(", "),
						if more > 0 {
							format!(", and {more} more")
						} else {
							String::new()
						}
					));
				}
				if entry.uses > 0 {
					out.push_str(&format!("used by {} groups in ATT&CK's data\n", entry.uses));
				}
			}
			Kind::Mitigation => {
				let of: Vec<String> = self
					.entries
					.iter()
					.enumerate()
					.filter(|(_, other)| other.mitigations.contains(&at))
					.take(NAMED)
					.map(|(other, _)| self.named(other))
					.collect();
				if !of.is_empty() {
					out.push_str(&format!("mitigates: {}\n", of.join(", ")));
				}
			}
			Kind::Group | Kind::Campaign => {
				if entry.uses > 0 {
					out.push_str(&format!(
						"uses {} techniques and software in ATT&CK's data\n",
						entry.uses
					));
				}
			}
			Kind::Tactic => {}
		}
		if !entry.version.is_empty() {
			out.push_str(&format!("ATT&CK's version of it: {}\n", entry.version));
		}
		out.push_str(&format!("url: {}\n", entry.url));
		out
	}

	/// The answer for words: every name or alias that holds them.
	fn many(&self, words: &[String], tactic: &str, limit: usize, asked: &str) -> String {
		let mut hits: Vec<usize> = self
			.entries
			.iter()
			.enumerate()
			.filter(|(_, entry)| {
				let names =
					format!("{} {}", entry.name, entry.aliases.join(" ")).to_lowercase();
				words.iter().all(|word| names.contains(word.as_str()))
			})
			.filter(|(_, entry)| {
				tactic.is_empty()
					|| matches!(entry.kind, Kind::Technique | Kind::Subtechnique)
						&& entry.tactics.iter().any(|named| named.starts_with(tactic))
			})
			.map(|(at, _)| at)
			.collect();
		hits.sort_by_key(|&at| {
			(
				self.entries[at].revoked,
				self.entries[at].kind,
				self.entries[at].id.clone(),
			)
		});
		let count = hits.len();
		hits.truncate(limit);
		let mut out = format!(
			"attack_lookup: {} name(s) in ATT&CK Enterprise {}{} hold every word · asked {asked}\n",
			count,
			self.version,
			if tactic.is_empty() {
				String::new()
			} else {
				format!(" under the tactic {tactic}")
			},
		);
		for (at, hit) in hits.iter().enumerate() {
			// What was revoked comes last in the list, and says what replaced it.
			let revoked = if self.entries[*hit].revoked {
				match self.entries[*hit].points_to {
					Some(to) => format!(", revoked for {}", self.named(to)),
					None => ", revoked".to_string(),
				}
			} else {
				String::new()
			};
			out.push_str(&format!(
				"{}. {} · {}{revoked}\n",
				at + 1,
				self.named(*hit),
				self.place(*hit, true)
			));
		}
		out
	}
}

pub(crate) async fn attack_lookup_in(
	args: &AttackLookupArgs,
	url: &str,
	dir: Option<&Path>,
) -> Result<String, ToolExecutionError> {
	let limit = limit_of(args.limit)?;
	let dir = dir.map_or_else(|| cache_dir("public-record"), Path::to_path_buf);
	let (attack, stale) = KEPT
		.get(url, &dir.join("attack.json"), READ, attack)
		.await?;
	let asked = now();
	let query = args.query.trim();
	let tactic = args
		.tactic
		.as_deref()
		.map(str::trim)
		.unwrap_or_default()
		.to_lowercase();
	if query.is_empty() {
		return Err(ToolExecutionError::other(
			"query is an ID or words, not empty",
		));
	}

	let mut out = if ID.is_match(&query.to_uppercase()) {
		match attack.by_id.get(&query.to_lowercase()) {
			Some(&at) => attack.one(at, &asked),
			None => format!(
				"attack_lookup: {query:?} · ATT&CK Enterprise {} · asked {asked}\nno object of ATT&CK Enterprise has that ID; a mobile or ICS technique is not in this bundle\n",
				attack.version
			),
		}
	} else {
		attack.many(&words_of(query), &tactic, limit, &asked)
	};
	if stale {
		out.push_str(
			"a copy of the bundle older than a day was read, because today's download failed\n",
		);
	}
	out.push_str("ATT&CK describes behaviour, not an actor: a technique's use says nothing about who used it\n");
	Ok(out)
}

pub struct AttackLookup;

impl Tool for AttackLookup {
	const NAME: &'static str = "attack_lookup";
	type Error = ToolExecutionError;
	type Args = AttackLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"MITRE ATT&CK for Enterprise: a technique, mitigation, group, software, campaign or tactic by its ID (T1059.001, M1042, G0016, TA0011), or every name that holds the words asked. Gives tactics, platforms, a summary, the mitigations and how many groups use it. The 55 MB bundle is read once a day.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["query"],"properties":{
			"query":{"type":"string","description":"An ATT&CK ID such as T1059.001 or M1042, or words a name or an alias must hold"},
			"tactic":{"type":"string","description":"Only techniques of this tactic, by its short name: execution, persistence, defense-evasion"},
			"limit":{"type":"integer","description":"How many names, when words are given: 1 to 50, 10 by default"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		attack_lookup_in(&args, BUNDLE, None).await
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::http::standin;
	use crate::loop_v1::tools::kept::scratch::Scratch;

	/// A bundle in the shape MITRE publishes, small.
	const BUNDLE_TEXT: &str = r#"{"type":"bundle","id":"bundle--1","objects":[
{"type":"identity","id":"identity--1","name":"MITRE"},
{"type":"x-mitre-collection","x_mitre_version":"20.1","modified":"2026-11-05T15:11:27.678Z","name":"Enterprise ATT&CK"},
{"type":"x-mitre-tactic","id":"x-mitre-tactic--exec","name":"Execution","x_mitre_shortname":"execution","description":"The adversary is trying to run code.(Citation: ATT&CK)","x_mitre_version":"1.0","external_references":[{"source_name":"mitre-attack","external_id":"TA0002","url":"https://attack.mitre.org/tactics/TA0002"}]},
{"type":"attack-pattern","id":"attack-pattern--t1059","name":"Command and Scripting Interpreter","description":"Adversaries may abuse [command and script interpreters](https://attack.mitre.org/techniques/T1059) to execute commands. The commands can be long, and they can be short, and a sentence may go on past where a reader wants it to stop, which is why the cut matters here, and why it is made at the end of a sentence.","kill_chain_phases":[{"kill_chain_name":"mitre-attack","phase_name":"execution"}],"x_mitre_platforms":["Windows","Linux"],"x_mitre_version":"2.7","external_references":[{"source_name":"mitre-attack","external_id":"T1059","url":"https://attack.mitre.org/techniques/T1059"}]},
{"type":"attack-pattern","id":"attack-pattern--ps","name":"PowerShell","x_mitre_is_subtechnique":true,"description":"Adversaries may abuse PowerShell commands and scripts for execution. PowerShell is a powerful interactive command-line interface.","x_mitre_platforms":["Windows","Linux","macOS"],"x_mitre_version":"1.6","external_references":[{"source_name":"mitre-attack","external_id":"T1059.001","url":"https://attack.mitre.org/techniques/T1059/001"}]},
{"type":"attack-pattern","id":"attack-pattern--old","name":"Command Wrapper (Old)","revoked":true,"description":"Revoked long ago.","external_references":[{"source_name":"mitre-attack","external_id":"T1143","url":"https://attack.mitre.org/techniques/T1143"}]},
{"type":"attack-pattern","id":"attack-pattern--hide","name":"Hide Artifacts","kill_chain_phases":[{"kill_chain_name":"mitre-attack","phase_name":"defense-evasion"}],"x_mitre_platforms":["Windows"],"x_mitre_deprecated":true,"description":"Adversaries may attempt to hide artifacts.","external_references":[{"source_name":"mitre-attack","external_id":"T1564","url":"https://attack.mitre.org/techniques/T1564"}]},
{"type":"course-of-action","id":"course-of-action--m1026","name":"Privileged Account Management","description":"Manage accounts.","external_references":[{"source_name":"mitre-attack","external_id":"M1026","url":"https://attack.mitre.org/mitigations/M1026"}]},
{"type":"course-of-action","id":"course-of-action--m1042","name":"Disable or Remove Feature or Program","description":"Remove it.","external_references":[{"source_name":"mitre-attack","external_id":"M1042","url":"https://attack.mitre.org/mitigations/M1042"}]},
{"type":"intrusion-set","id":"intrusion-set--g0016","name":"APT41","aliases":["Wicked Panda","Br0nce Root"],"description":"[APT41](https://attack.mitre.org/groups/G0016) is a threat group.","external_references":[{"source_name":"mitre-attack","external_id":"G0016","url":"https://attack.mitre.org/groups/G0016"}]},
{"type":"tool","id":"tool--empire","name":"PowerShell Empire","description":"A framework.","external_references":[{"source_name":"mitre-attack","external_id":"S0128","url":"https://attack.mitre.org/software/S0128"}]},
{"type":"x-mitre-detection-strategy","id":"x-mitre-detection-strategy--d1","name":"Detected","external_references":[{"source_name":"mitre-attack","external_id":"DET0103","url":"x"}]},
{"type":"relationship","relationship_type":"subtechnique-of","source_ref":"attack-pattern--ps","target_ref":"attack-pattern--t1059"},
{"type":"relationship","relationship_type":"revoked-by","source_ref":"attack-pattern--old","target_ref":"attack-pattern--hide"},
{"type":"relationship","relationship_type":"mitigates","source_ref":"course-of-action--m1026","target_ref":"attack-pattern--t1059"},
{"type":"relationship","relationship_type":"mitigates","source_ref":"course-of-action--m1042","target_ref":"attack-pattern--ps"},
{"type":"relationship","relationship_type":"uses","source_ref":"intrusion-set--g0016","target_ref":"attack-pattern--ps"},
{"type":"relationship","relationship_type":"uses","source_ref":"intrusion-set--g0016","target_ref":"tool--empire"},
{"type":"relationship","relationship_type":"detects","source_ref":"x-mitre-detection-strategy--d1","target_ref":"attack-pattern--t1059"}
]}"#;

	fn index() -> Attack {
		attack(BUNDLE_TEXT).expect("the fixture reads")
	}

	fn at(index: &Attack, id: &str) -> usize {
		*index.by_id.get(&id.to_lowercase()).expect("in the index")
	}

	fn words(text: &str) -> Vec<String> {
		words_of(text)
	}

	fn ask(query: &str) -> AttackLookupArgs {
		AttackLookupArgs {
			query: query.to_string(),
			tactic: None,
			limit: None,
		}
	}

	#[test]
	fn the_bundle_is_read_object_by_object() {
		let found = objects(BUNDLE_TEXT).unwrap();
		assert_eq!(found.len(), 19);
		for slice in &found {
			serde_json::from_str::<Value>(slice).expect("each object is JSON");
		}
		assert!(found[0].starts_with("{\"type\":\"identity\""));
		assert!(objects("{\"type\":\"bundle\"}").is_err());
		assert!(objects("{\"objects\": 7}").is_err());
		// A bracket inside a string is not a bracket, and an escape is an escape.
		let tricky =
			objects(r#"{"objects":[{"a":"{]\""},{"b":2},{"c":{"d":[1,{"e":"}"}]}}]}"#)
				.unwrap();
		assert_eq!(tricky.len(), 3);
		assert_eq!(tricky[2], r#"{"c":{"d":[1,{"e":"}"}]}}"#);
	}

	#[test]
	fn an_id_gives_one_object_with_what_surrounds_it() {
		let index = index();
		assert_eq!(index.version, "20.1");
		assert_eq!(index.modified, "2026-11-05");
		assert_eq!(index.entries.len(), 9);
		let found = index.one(at(&index, "T1059.001"), "NOW");
		for said in [
			"attack_lookup: T1059.001 PowerShell · a sub-technique of T1059 Command and Scripting Interpreter · ATT&CK Enterprise 20.1, as of 2026-11-05 · asked NOW\n",
			"\ntactics: execution · platforms: Windows, Linux, macOS\nAdversaries may abuse PowerShell commands and scripts for execution. PowerShell is a powerful interactive command-line interface.\n",
			"mitigations (1): M1042 Disable or Remove Feature or Program\n",
			"used by 1 groups in ATT&CK's data\n",
			"ATT&CK's version of it: 1.6\n",
			"url: https://attack.mitre.org/techniques/T1059/001\n",
		] {
			assert!(found.contains(said), "missing {said:?} in\n{found}");
		}

		let mitigation = index.one(at(&index, "M1026"), "NOW");
		assert!(
			mitigation.starts_with(
				"attack_lookup: M1026 Privileged Account Management · mitigation · ATT&CK Enterprise 20.1"
			),
			"{mitigation}"
		);
		assert!(
			mitigation.contains("mitigates: T1059 Command and Scripting Interpreter\n"),
			"{mitigation}"
		);

		// A link keeps its label.
		let group = index.one(at(&index, "G0016"), "NOW");
		assert!(
			group.contains("aliases: Wicked Panda, Br0nce Root\n"),
			"{group}"
		);
		assert!(group.contains("APT41 is a threat group.\n"), "{group}");
		assert!(
			group.contains("uses 2 techniques and software in ATT&CK's data\n"),
			"{group}"
		);

		let tactic = index.one(at(&index, "TA0002"), "NOW");
		assert!(
			tactic.contains("tactic · ATT&CK Enterprise 20.1"),
			"{tactic}"
		);
		assert!(
			tactic.contains("The adversary is trying to run code.\n"),
			"{tactic}"
		);
	}

	#[test]
	fn a_revoked_object_and_a_deprecated_one_say_so() {
		let index = index();
		let found = index.one(at(&index, "T1143"), "NOW");
		assert!(
			found.contains("revoked: replaced by T1564 Hide Artifacts\n"),
			"{found}"
		);
		let found = index.one(at(&index, "T1564"), "NOW");
		assert!(
			found.contains("deprecated: ATT&CK no longer maintains it\n"),
			"{found}"
		);
	}

	#[test]
	fn words_give_names_and_a_tactic_narrows_them() {
		let index = index();
		let found = index.many(&words("PowerShell!"), "", 10, "NOW");
		assert!(
			found.starts_with(
				"attack_lookup: 2 name(s) in ATT&CK Enterprise 20.1 hold every word · asked NOW\n"
			),
			"{found}"
		);
		assert!(
			found.contains("1. T1059.001 PowerShell · a sub-technique of T1059 Command and Scripting Interpreter · tactics: execution · platforms: Windows, Linux, macOS\n"),
			"{found}"
		);
		assert!(
			found.contains("2. S0128 PowerShell Empire · software\n"),
			"{found}"
		);

		let found = index.many(&words("powershell"), "defense-evasion", 10, "NOW");
		assert!(
			found.starts_with("attack_lookup: 0 name(s) in ATT&CK Enterprise 20.1 under the tactic defense-evasion hold every word"),
			"{found}"
		);
		// An alias is a name too, and a limit cuts the list.
		let found = index.many(&words("wicked"), "", 10, "NOW");
		assert!(found.contains("1. G0016 APT41 · group\n"), "{found}");
		// A revoked object comes after the live ones, and says what replaced it.
		let found = index.many(&words("command"), "", 10, "NOW");
		assert!(found.contains("2 name(s)"), "{found}");
		assert!(
			found.contains(
				"2. T1143 Command Wrapper (Old) · technique, revoked for T1564 Hide Artifacts\n"
			),
			"{found}"
		);
		let found = index.many(&words("powershell"), "", 1, "NOW");
		assert!(
			found.contains("2 name(s)") && !found.contains("2. S0128"),
			"{found}"
		);
	}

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

	#[tokio::test]
	async fn the_tool_reads_a_kept_bundle_once_and_says_when_it_is_stale() {
		let (base, seen) = standin::serve(vec![
			standin::route("/attack.json", 200, "application/json", BUNDLE_TEXT),
			standin::route("/attack-down", 503, "text/plain", "later"),
			standin::route(
				"/attack-torn",
				200,
				"application/json",
				"{\"objects\":[{\"type\":\"relationship\"",
			),
		]);
		let dir = Scratch::new("attack");
		let found =
			attack_lookup_in(&ask("t1059"), &format!("{base}/attack.json"), Some(&dir.0))
				.await
				.unwrap();
		for said in [
			"attack_lookup: T1059 Command and Scripting Interpreter · technique · ATT&CK Enterprise 20.1, as of 2026-11-05 · asked ",
			"tactics: execution · platforms: Windows, Linux\n",
			"Adversaries may abuse command and script interpreters to execute commands. The commands can be long, and they can be short, and a sentence may go on past where a reader wants it to stop, which is why the cut matters here, and why it is made at the end of a sentence.\n",
			"mitigations (1): M1026 Privileged Account Management\n",
			"url: https://attack.mitre.org/techniques/T1059\n",
			"ATT&CK describes behaviour, not an actor: a technique's use says nothing about who used it\n",
		] {
			assert!(found.contains(said), "missing {said:?} in\n{found}");
		}
		assert_eq!(
			std::fs::read_to_string(dir.0.join("attack.json")).unwrap(),
			BUNDLE_TEXT
		);

		let unknown =
			attack_lookup_in(&ask("T9999"), &format!("{base}/attack.json"), Some(&dir.0))
				.await
				.unwrap();
		assert!(
			unknown.contains("no object of ATT&CK Enterprise has that ID"),
			"{unknown}"
		);
		let words = attack_lookup_in(
			&ask("wicked panda"),
			&format!("{base}/attack.json"),
			Some(&dir.0),
		)
		.await
		.unwrap();
		assert!(words.contains("1. G0016 APT41 · group"), "{words}");
		assert_eq!(
			seen.lock().unwrap().len(),
			1,
			"the bundle was asked for once"
		);

		let stale = Scratch::new("attack-stale");
		stale.kept("attack.json", BUNDLE_TEXT, 2);
		let found = attack_lookup_in(
			&ask("M1042"),
			&format!("{base}/attack-down"),
			Some(&stale.0),
		)
		.await
		.unwrap();
		assert!(
			found.contains("M1042 Disable or Remove Feature or Program · mitigation"),
			"{found}"
		);
		assert!(
			found.contains(
				"a copy of the bundle older than a day was read, because today's download failed"
			),
			"{found}"
		);

		let fresh = Scratch::new("attack-torn");
		let torn = attack_lookup_in(
			&ask("T1059"),
			&format!("{base}/attack-torn"),
			Some(&fresh.0),
		)
		.await;
		assert!(torn.is_err(), "a torn bundle is no bundle");
		assert!(
			!fresh.0.join("attack.json").exists(),
			"a torn bundle is kept nowhere"
		);
		let refused = attack_lookup_in(
			&AttackLookupArgs {
				limit: Some(0),
				..ask("T1059")
			},
			&format!("{base}/attack.json"),
			Some(&dir.0),
		)
		.await;
		assert!(
			refused
				.expect_err("refused")
				.to_string()
				.contains("limit must be 1..=50")
		);
	}

	/// Live smoke, run by hand, with no key: `cargo test --locked -- --ignored live_attack`
	#[tokio::test]
	#[ignore = "downloads the real bundle, 55 MB"]
	async fn live_attack_bundle() {
		let started = std::time::Instant::now();
		for (query, tactic) in [("T1059.001", None), ("powershell", Some("execution"))] {
			let found = attack_lookup_in(
				&AttackLookupArgs {
					query: query.to_string(),
					tactic: tactic.map(str::to_string),
					limit: Some(5),
				},
				BUNDLE,
				None,
			)
			.await
			.unwrap_or_else(|error| format!("(not answered) {error}"));
			eprintln!("--- {query}, {:?}\n{found}", started.elapsed());
		}
	}
}
