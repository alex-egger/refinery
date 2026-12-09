use super::*;

#[test]
fn the_summary_names_what_is_installed_without_pretending_to_know_more() {
	let text = summary();
	assert!(!text.is_empty());
	assert!(text.contains("PATH"));
}

#[test]
fn every_tool_is_named_whichever_are_installed() {
	for (text, tools) in [
		(security_summary(), SCANNERS),
		(defense_summary(), DEFENSE_TOOLS),
		(rust_summary(), RUST_TOOLS),
		(python_summary(), PYTHON_TOOLS),
	] {
		assert!(text.contains("PATH"), "{text}");
		for name in tools {
			assert!(text.contains(name), "{name} missing from: {text}");
		}
	}
}
