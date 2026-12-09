use super::*;

#[test]
fn ceilings_are_nested_and_commit_and_shell_are_strong_root_only() {
	for name in MINIMAL {
		assert!(COMPACT.contains(name), "{name}");
	}
	for name in COMPACT {
		assert!(FULL.contains(name), "{name}");
	}
	for model in [ModelSpec::Cheap, ModelSpec::Hy4] {
		assert!(!native_tool_allowed(&model, "shell"));
		assert!(!native_tool_allowed(&model, "commit_host_patch"));
	}
	assert!(native_tool_allowed(&ModelSpec::Kimi, "shell"));
	assert!(native_tool_allowed(&ModelSpec::Kimi, "commit_host_patch"));
	// Any model named in the config gets `shell` too: each command waits for the user.
	let custom = ModelSpec::Custom("provider/model".to_string());
	assert!(native_tool_allowed(&custom, "shell"));
	assert!(!native_tool_allowed(&custom, "commit_host_patch"));
}

#[test]
fn the_local_model_gets_seven_tools_and_no_swarm() {
	let local = ModelSpec::Local;
	assert_eq!(model_tool_ceiling(&local).len(), 7);
	for name in [
		"read_file",
		"write_file",
		"patch_lines",
		"grep",
		"shell",
		"read_directory",
		"image_gen",
	] {
		assert!(native_tool_allowed(&local, name), "{name}");
	}
	for withheld in [
		"delegate_task",
		"swarm_orchestrate",
		"commit_host_patch",
		"cargo_verify",
	] {
		assert!(!native_tool_allowed(&local, withheld), "{withheld}");
	}
}

#[test]
fn the_model_on_this_machine_reads_a_picture_only_with_a_vision_model_beside_it() {
	assert_eq!(local_ceiling(false).len(), 7);
	let seeing = local_ceiling(true);
	assert_eq!(seeing.len(), 8);
	// The same seven, in the same order, and then the one that reads a picture.
	assert_eq!(&seeing[..7], LOCAL);
	assert_eq!(seeing[7], "image_read");
}

#[test]
fn filtering_preserves_role_order_without_widening() {
	assert_eq!(
		filter_model_tools(
			&ModelSpec::Cheap,
			[
				"read_file",
				"shell",
				"pdf_read",
				"not_a_tool",
				"patch_lines"
			],
		),
		["read_file", "pdf_read", "patch_lines"]
	);
}
