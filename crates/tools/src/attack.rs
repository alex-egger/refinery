//! `attack_lookup`: MITRE ATT&CK for Enterprise, from its STIX bundle.
//!
//! The bundle is 55 MB and changes by the release, not by the day. It is kept for a day under
//! the cache and read once into a small index for this process. ATT&CK describes behaviour; it
//! does not say who acted.
//!
//! One concern a file, under this one: `index`, which reads the bundle into that index; the
//! tool that answers from it is here.

use refinery_base::tool_impl;
use std::{path::Path, sync::LazyLock};

use regex::Regex;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;

use super::{
	kept::{Kept, Spec, cache_dir},
	public_record::{limit_of, words_of},
};
use refinery_memory::now;

mod index;

use index::{Attack, Kind, attack};

/// The bundle, as MITRE publishes it on its data repository.
pub const BUNDLE: &str = "https://raw.githubusercontent.com/mitre-attack/attack-stix-data/master/enterprise-attack/enterprise-attack.json";

/// How the bundle is read: 55 MB, and it may take its time.
const READ: Spec = Spec {
	patience: std::time::Duration::from_secs(180),
	max: 96 * 1024 * 1024,
	accept: "application/json",
};

static KEPT: Kept<Attack> = Kept::new();

static ID: LazyLock<Regex> = LazyLock::new(|| {
	refinery_base::shipped_pattern(r"^(TA|T|M|G|S|C)\d{4}(\.\d{3})?$", "ATT&CK id")
});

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

pub async fn attack_lookup_in(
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

tool_impl! {
	AttackLookup {
		name: "attack_lookup",
		args: AttackLookupArgs,
		description: "MITRE ATT&CK for Enterprise: a technique, mitigation, group, software, campaign or tactic by its ID (T1059.001, M1042, G0016, TA0011), or every name that holds the words asked. Gives tactics, platforms, a summary, the mitigations and how many groups use it. The 55 MB bundle is read once a day.",
		parameters: json!({"type":"object","required":["query"],"properties":{
					"query":{"type":"string","description":"An ATT&CK ID such as T1059.001 or M1042, or words a name or an alias must hold"},
					"tactic":{"type":"string","description":"Only techniques of this tactic, by its short name: execution, persistence, defense-evasion"},
					"limit":{"type":"integer","description":"How many names, when words are given: 1 to 50, 10 by default"}
				}}),
		call: args => attack_lookup_in(&args, BUNDLE, None).await,
	}
}

#[cfg(test)]
mod tests;
