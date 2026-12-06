//! What the user has answered this run: for a tool, for a whole class, or for everything. An
//! answer holds until it is taken back, and is never written to disk.

use std::{
	collections::BTreeMap,
	sync::{LazyLock, RwLock},
};

use super::SHELL;
use super::classes::{CLASSES, Group, PermissionClass};
/// What happens when the root model calls a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
	/// Ask the user, every time.
	Ask,
	/// The user has allowed it for the rest of the run.
	Allow,
	/// The user has blocked it for the rest of the run.
	Block,
}

impl Rule {
	/// The answer as a sentence ends with it: "allowed", "blocked".
	pub(crate) fn name(self) -> &'static str {
		match self {
			Self::Ask => "asks",
			Self::Allow => "allowed",
			Self::Block => "blocked",
		}
	}

	pub(crate) fn label(self) -> &'static str {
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
}

static RULES: LazyLock<RwLock<Rules>> = LazyLock::new(|| RwLock::new(Rules::default()));

fn rules() -> std::sync::RwLockWriteGuard<'static, Rules> {
	RULES.write().unwrap_or_else(|error| error.into_inner())
}

/// What happens to a call of `tool`, given its class.
pub(crate) fn rule_for(tool: &str, class: PermissionClass) -> Rule {
	if tool == SHELL {
		return Rule::Ask;
	}
	let rules = RULES.read().unwrap_or_else(|error| error.into_inner());
	rules
		.tools
		.get(tool)
		.or_else(|| rules.classes.get(&class))
		.copied()
		.unwrap_or(Rule::Ask)
}

/// What the user answered for a whole class, when they did.
pub(crate) fn class_rule(class: PermissionClass) -> Rule {
	RULES
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.classes
		.get(&class)
		.copied()
		.unwrap_or(Rule::Ask)
}

/// The user answered for `group`.
pub(crate) fn answer(group: &Group, rule: Rule) {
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
pub(crate) fn forget(group: &Group) {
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
pub(crate) fn answered() -> Vec<(String, Rule)> {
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

#[cfg(test)]
mod tests {
	use super::super::{SHELL, class_of};
	use super::*;
	use crate::loop_v1::catalog::ROOT_NATIVE_TOOL_NAMES;

	/// The answers are one table for the whole process, so the tests that change it take turns.
	static TAKE_TURNS: std::sync::Mutex<()> = std::sync::Mutex::new(());

	fn turn() -> std::sync::MutexGuard<'static, ()> {
		TAKE_TURNS.lock().unwrap_or_else(|error| error.into_inner())
	}

	#[test]
	fn an_answer_for_one_tool_wins_over_its_class() {
		let _turn = turn();
		answer(&Group::Class(PermissionClass::Read), Rule::Allow);
		assert_eq!(
			rule_for("grep", PermissionClass::Read),
			Rule::Allow,
			"a class answer covers its tools"
		);
		assert_eq!(rule_for("write_file", PermissionClass::Write), Rule::Ask);
		answer(&Group::Tool("read_file".into()), Rule::Block);
		assert_eq!(
			rule_for("read_file", PermissionClass::Read),
			Rule::Block,
			"a tool answer wins over its class"
		);
		forget(&Group::Tool("read_file".into()));
		assert_eq!(
			rule_for("read_file", PermissionClass::Read),
			Rule::Allow,
			"back to the class answer"
		);
		forget(&Group::Class(PermissionClass::Read));
		assert_eq!(rule_for("read_file", PermissionClass::Read), Rule::Ask);
	}

	#[test]
	fn an_answer_for_everything_leaves_the_shell_alone() {
		let _turn = turn();
		answer(&Group::All, Rule::Allow);
		for name in ROOT_NATIVE_TOOL_NAMES.iter().copied() {
			let class = class_of(name).unwrap();
			if name == SHELL {
				assert_eq!(rule_for(name, class), Rule::Ask, "the shell always asks");
			} else {
				assert_eq!(rule_for(name, class), Rule::Allow, "{name}");
			}
		}
		assert_eq!(
			rule_for("an_mcp_tool", PermissionClass::Write),
			Rule::Allow,
			"an unknown tool shares the write answer"
		);
		forget(&Group::All);
		assert_eq!(rule_for("write_file", PermissionClass::Write), Rule::Ask);
	}

	#[test]
	fn answers_are_listed_tools_first() {
		let _turn = turn();
		assert!(answered().is_empty());
		answer(&Group::Tool("delete_file".into()), Rule::Block);
		answer(&Group::Class(PermissionClass::Read), Rule::Allow);
		assert_eq!(
			answered(),
			vec![
				("delete_file".to_string(), Rule::Block),
				("read".to_string(), Rule::Allow)
			]
		);
		forget(&Group::All);
		assert!(answered().is_empty());
	}
}
