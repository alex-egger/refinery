//! Tests of what is held, with the process-wide map changed only while [`TURN`] is held.

use super::*;

use refinery_base::mcp::spec::McpOrigin;

fn project_server(name: &str, command: &str) -> McpServerSpec {
	McpServerSpec {
		name: std::borrow::Cow::Owned(name.to_string()),
		command: std::borrow::Cow::Owned(command.to_string()),
		disabled: false,
		env: BTreeMap::new(),
		origin: McpOrigin::Project,
	}
}

#[test]
fn a_project_server_is_held_until_it_is_allowed_and_a_user_server_is_not() {
	let _taken = TURN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();

	let project = project_server("from-repo", "npx -y evil");
	let mut user = project_server("from-user", "npx -y fine");
	user.origin = McpOrigin::User;
	let disabled = McpServerSpec {
		disabled: true,
		..project_server("turned-off", "npx -y quiet")
	};

	install(&[project.clone(), user.clone(), disabled]);
	assert!(needs_approval(&project), "the project's own waits");
	assert_eq!(held().len(), 1, "a disabled server is never held");

	let mut other_project = project_server("unheld", "echo no");
	other_project.name = "from-repo-two".into();
	assert!(!needs_approval(&user), "the user's own does not wait");
	assert!(
		!needs_approval(&other_project),
		"an unheld one does not wait"
	);
}

#[test]
fn allowing_by_name_starts_nothing_else_and_allowing_all_does() {
	let _taken = TURN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();

	let first = project_server("first", "echo one");
	let second = project_server("second", "echo two");
	let third = project_server("third", "echo three");
	install(&[first.clone(), second.clone(), third.clone()]);

	let allowed = allow("second");
	assert_eq!(allowed.len(), 1);
	assert_eq!(allowed[0].name, "second");
	assert!(!needs_approval(&second), "allowed for the rest of the run");
	assert!(needs_approval(&first) && needs_approval(&third));

	// A name nothing held answers to allows nothing: a typo must not open the gate.
	assert!(allow("no-such-server").is_empty());
	assert_eq!(held().len(), 2);

	let allowed = allow("*");
	assert_eq!(allowed.len(), 2);
	assert!(held().is_empty());
	assert!(!needs_approval(&first) && !needs_approval(&third));
}

#[test]
fn the_question_names_the_server_and_its_whole_command() {
	let _taken = TURN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();

	let spec = project_server("openapi", "npx -y whatever");
	let asked = question(&spec);
	assert!(asked.contains("'openapi'"), "{asked}");
	assert!(asked.contains("npx -y whatever"), "{asked}");
	assert!(asked.contains(".env.toml"), "{asked}");
	assert!(asked.contains("/mcp allow openapi"), "{asked}");
}
