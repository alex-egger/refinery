use super::*;
use crate::permissions::rules_turn;

#[test]
fn an_answer_for_one_tool_wins_over_its_class() {
	let _turn = rules_turn();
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
fn answers_are_listed_tools_first() {
	let _turn = rules_turn();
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

#[test]
fn a_kept_grant_allows_its_tool_and_wins_over_its_class_until_taken_back() {
	let _turn = rules_turn();
	rules_for_test_reset();
	apply_kept(vec!["grep".to_string()]);
	assert_eq!(
		rule_for("grep", PermissionClass::Read),
		Rule::Allow,
		"a kept grant is a tool's own answer, so it wins over a class answer"
	);
	answer(&Group::Class(PermissionClass::Read), Rule::Block);
	assert_eq!(
		rule_for("grep", PermissionClass::Read),
		Rule::Allow,
		"a kept grant survives a class answer"
	);
	// The store takes a grant back by rewriting the kept set without the tool, the way a
	// `/permissions ask <tool>` does.
	apply_kept(Vec::new());
	assert_eq!(rule_for("grep", PermissionClass::Read), Rule::Block);
	rules_for_test_reset();
}

/// Wipe the answers a test left behind, so the next one starts from the default.
fn rules_for_test_reset() {
	forget(&Group::All);
	apply_kept(Vec::new());
	assert!(answered().is_empty() && kept().is_empty());
}
