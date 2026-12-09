use super::*;

/// A grant, written the way a config file writes one.
fn grant(role: Option<&str>, commands: &[&str]) -> ShellGrant {
	ShellGrant {
		role: role.map(str::to_string),
		commands: commands.iter().map(|command| command.to_string()).collect(),
	}
}

#[test]
fn an_empty_policy_allows_nothing() {
	let policy = UnattendedPolicy::default();
	assert!(policy.is_empty());
	assert!(matches!(
		policy.decide(Some("polecat"), "cargo test"),
		ShellDecision::Denied(_)
	));
}

#[test]
fn a_grant_reaches_only_the_role_it_names() {
	let policy = UnattendedPolicy::new(vec![grant(Some("polecat"), &["cargo test*"])]);
	assert_eq!(
		policy.decide(Some("polecat"), "cargo test --workspace"),
		ShellDecision::Allowed
	);
	assert!(matches!(
		policy.decide(Some("research"), "cargo test --workspace"),
		ShellDecision::Denied(_)
	));
	// A caller with no role to name is not the role the grant names.
	assert!(matches!(
		policy.decide(None, "cargo test --workspace"),
		ShellDecision::Denied(_)
	));
}

#[test]
fn a_grant_with_no_role_reaches_every_role() {
	let policy = UnattendedPolicy::new(vec![grant(None, &["git status"])]);
	assert_eq!(
		policy.decide(Some("polecat"), "git status"),
		ShellDecision::Allowed
	);
	assert_eq!(
		policy.decide(Some("research"), "git status"),
		ShellDecision::Allowed
	);
	assert_eq!(policy.decide(None, "git status"), ShellDecision::Allowed);
}

#[test]
fn a_pattern_must_match_the_whole_command() {
	let policy = UnattendedPolicy::new(vec![grant(None, &["cargo test*", "cargo fmt --all"])]);
	assert_eq!(policy.decide(None, "cargo test"), ShellDecision::Allowed);
	assert_eq!(
		policy.decide(None, "cargo test --workspace --locked"),
		ShellDecision::Allowed
	);
	assert_eq!(
		policy.decide(None, "cargo fmt --all"),
		ShellDecision::Allowed
	);
	// The pattern is anchored: a prefix of it is not enough, and a suffix of it is not either.
	assert!(matches!(
		policy.decide(None, "cargo fmt --all --check"),
		ShellDecision::Denied(_)
	));
	assert!(matches!(
		policy.decide(None, "cargo"),
		ShellDecision::Denied(_)
	));
	assert!(matches!(
		policy.decide(None, "sudo cargo test"),
		ShellDecision::Denied(_)
	));
}

#[test]
fn a_command_that_carries_another_is_refused_whatever_the_grant_says() {
	let policy = UnattendedPolicy::new(vec![grant(None, &["cargo test*"])]);
	for command in [
		"cargo test && rm -rf /",
		"cargo test; rm -rf /",
		"cargo test | tee log",
		"cargo test > out.txt",
		"cargo test `whoami`",
		"cargo test $(whoami)",
		"cargo test\nrm -rf /",
	] {
		assert!(
			matches!(policy.decide(None, command), ShellDecision::Denied(_)),
			"{command}"
		);
	}
}

#[test]
fn an_empty_command_is_refused_even_by_a_grant_that_matches_everything() {
	let policy = UnattendedPolicy::new(vec![grant(None, &["*"])]);
	assert!(matches!(
		policy.decide(None, "   "),
		ShellDecision::Denied(_)
	));
}

#[test]
fn a_refusal_names_the_command_and_the_role() {
	let policy = UnattendedPolicy::new(vec![grant(Some("polecat"), &["cargo test"])]);
	let ShellDecision::Denied(reason) = policy.decide(Some("research"), "cargo test") else {
		panic!("a role the grant does not name is refused");
	};
	assert!(reason.contains("cargo test"), "{reason}");
	assert!(reason.contains("research"), "{reason}");
}

#[test]
fn a_glob_matches_the_whole_string_or_nothing() {
	assert!(glob_match("cargo *", "cargo test --workspace"));
	assert!(glob_match("*", "anything"));
	assert!(glob_match("cargo ?est", "cargo test"));
	assert!(glob_match("cargo test", "cargo test"));
	assert!(!glob_match("cargo test", "cargo test --workspace"));
	assert!(!glob_match("cargo ?est", "cargo teest"));
	assert!(!glob_match("", "cargo"));
	assert!(glob_match("", ""));
}
