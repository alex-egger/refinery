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
