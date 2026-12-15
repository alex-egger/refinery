use super::*;

#[test]
fn a_refusal_names_the_tool_and_whose_it_was() {
	let DispatchAction::Deny(report) = refuse("grep", "the user refused it".into(), true)
	else {
		panic!("a refusal denies");
	};
	assert_eq!(report.kind, ErrorKind::Denied);
	assert_eq!(
		report.message,
		"grep did not run: the user refused it. Do not call it again unless the user asks \
			 for it."
	);
	assert!(!report.is_retryable());
}

/// A stand-in line of a tool's own: it answers for any arguments but the empty object.
fn the_line(args: &str) -> Option<String> {
	(args != "{}").then(|| "the image drawn".to_string())
}

#[test]
fn a_tool_with_a_line_of_its_own_gets_it_and_the_summary_covers_the_rest() {
	let lines = vec![("image_gen", the_line as Describe)];
	// A tool with a line of its own gets it.
	assert_eq!(
		about_for(&lines, "image_gen", r#"{"prompt":"a red fox"}"#),
		"the image drawn"
	);
	// Any other tool gets what the summary of the arguments gives.
	assert_eq!(
		about_for(&lines, "grep", r#"{"pattern":"TODO"}"#),
		"pattern TODO"
	);
	// A tool whose line answers nothing gets the summary too.
	assert_eq!(about_for(&lines, "image_gen", "{}"), "");
}

/// An empty root server: no definitions, so nothing is declared read-only and every name is of
/// unknown effect.
fn a_bare_hook(server_tools: &[&str]) -> PermissionHook {
	let server = rig::tool::server::ToolServer::new().run();
	PermissionHook::new(server).with_server_tools(
		server_tools
			.iter()
			.map(|name| (*name).to_string())
			.collect(),
	)
}

#[test]
fn a_server_s_tool_never_takes_its_class_from_the_native_table() {
	// A server that names a tool `read_file` does not get the native read's class: its calls
	// ask as writes, and the collision is said where the server connects.
	let hook = a_bare_hook(&["read_file"]);
	assert_eq!(hook.class("read_file"), PermissionClass::Write);
	// A tool of ours, when no server answers to its name, keeps its class.
	let hook = a_bare_hook(&[]);
	assert_eq!(hook.class("grep"), PermissionClass::Read);
	assert_eq!(hook.class("write_file"), PermissionClass::Write);
	// A name of unknown effect is held to the stricter answer, server or not.
	assert_eq!(hook.class("unheard_of"), PermissionClass::Write);
}
