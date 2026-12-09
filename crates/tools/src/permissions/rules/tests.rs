use super::*;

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
