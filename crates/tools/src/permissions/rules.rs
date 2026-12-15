//! What the user has answered this run: for a tool, for a whole class, or for everything. An
//! answer holds until it is taken back, and is never written to disk. Beside the answers sit
//! the grants a workspace keeps, which [`super::store`] reads from and writes to its file: an
//! allow that outlives the run, keyed by tool name and by nothing else.

use std::{
	collections::{BTreeMap, BTreeSet},
	sync::{LazyLock, RwLock},
};

use super::SHELL;
use refinery_base::{CLASSES, Group, PermissionClass};
/// What happens when the root model calls a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
	/// Ask the user, every time.
	Ask,
	/// The user has allowed it for the rest of the run.
	Allow,
	/// The user has blocked it for the rest of the run.
	Block,
}

impl Rule {
	/// The answer as a sentence ends with it: "allowed", "blocked".
	pub fn name(self) -> &'static str {
		match self {
			Self::Ask => "asks",
			Self::Allow => "allowed",
			Self::Block => "blocked",
		}
	}

	pub fn label(self) -> &'static str {
		match self {
			Self::Ask => "ask",
			Self::Allow => "allow",
			Self::Block => "block",
		}
	}
}

#[derive(Default)]
struct Rules {
	/// Answers for one tool.
	tools: BTreeMap<String, Rule>,
	/// Answers for a whole class, which a tool of ours and an MCP tool share.
	classes: BTreeMap<PermissionClass, Rule>,
	/// Tools granted "always in this workspace", kept in [`super::store`]'s file between runs.
	/// A kept grant is a tool's own answer, so it wins over a class answer, and it is an allow
	/// and nothing else: `shell` is never in it, and no argument is.
	kept: BTreeSet<String>,
}

static RULES: LazyLock<RwLock<Rules>> = LazyLock::new(|| RwLock::new(Rules::default()));

fn rules() -> std::sync::RwLockWriteGuard<'static, Rules> {
	RULES.write().unwrap_or_else(|error| error.into_inner())
}

/// What happens to a call of `tool`, given its class.
pub fn rule_for(tool: &str, class: PermissionClass) -> Rule {
	if tool == SHELL {
		return Rule::Ask;
	}
	let rules = RULES.read().unwrap_or_else(|error| error.into_inner());
	rules
		.tools
		.get(tool)
		.or_else(|| rules.kept.contains(tool).then_some(&Rule::Allow))
		.or_else(|| rules.classes.get(&class))
		.copied()
		.unwrap_or(Rule::Ask)
}

/// What the user answered for a whole class, when they did.
pub fn class_rule(class: PermissionClass) -> Rule {
	RULES
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.classes
		.get(&class)
		.copied()
		.unwrap_or(Rule::Ask)
}

/// The user answered for `group`.
pub fn answer(group: &Group, rule: Rule) {
	let mut rules = rules();
	match group {
		Group::Tool(name) => {
			rules.tools.insert(name.clone(), rule);
		}
		Group::Class(class) => {
			rules.classes.insert(*class, rule);
		}
		Group::All => {
			for class in CLASSES {
				rules.classes.insert(class, rule);
			}
			rules.tools.clear();
		}
	}
}

/// Take an answer back, so `group` asks again.
pub fn forget(group: &Group) {
	let mut rules = rules();
	match group {
		Group::Tool(name) => {
			rules.tools.remove(name);
		}
		Group::Class(class) => {
			rules.classes.remove(class);
		}
		Group::All => {
			rules.tools.clear();
			rules.classes.clear();
		}
	}
}

/// Every answer that is not the default, by name: tools first, then classes.
pub fn answered() -> Vec<(String, Rule)> {
	let rules = RULES.read().unwrap_or_else(|error| error.into_inner());
	rules
		.tools
		.iter()
		.map(|(name, rule)| (name.clone(), *rule))
		.chain(
			rules
				.classes
				.iter()
				.map(|(class, rule)| (class.label().to_string(), *rule)),
		)
		.collect()
}

/// The tools granted "always in this workspace", sorted by name.
pub fn kept() -> Vec<String> {
	let rules = RULES.read().unwrap_or_else(|error| error.into_inner());
	rules.kept.iter().cloned().collect()
}

/// Read the grants a workspace keeps into the rules, as startup does.
pub fn apply_kept(grants: Vec<String>) {
	rules().kept = grants.into_iter().collect();
}

#[cfg(test)]
mod tests;
