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
fn the_local_model_gets_eight_tools_and_no_swarm_by_default() {
	let local = local_ceiling(false);
	assert_eq!(local.len(), 8);
	for name in [
		"read_file",
		"write_file",
		"patch_lines",
		"grep",
		"shell",
		"read_directory",
		"image_gen",
		"image_read",
	] {
		assert!(local.contains(&name), "{name}");
	}
	for withheld in [
		"delegate_task",
		"swarm_orchestrate",
		"escalate_blocker",
		"commit_host_patch",
		"cargo_verify",
		"scratchpad",
		"ooda",
		"recall",
		"remember",
	] {
		assert!(!local.contains(&withheld), "{withheld}");
	}
}

#[test]
fn the_model_on_this_machine_is_always_offered_the_tool_that_reads_a_picture() {
	// The vision model is fetched on the first call, so the tool is offered either way.
	let local = local_ceiling(false);
	assert_eq!(local.len(), 8);
	assert_eq!(local[7], "image_read");
	assert!(native_tool_allowed(&ModelSpec::Local, "image_read"));
}

#[test]
fn local_orchestration_adds_exactly_the_three_swarm_tools() {
	let base = local_ceiling(false);
	let orchestrating = local_ceiling(true);
	assert_eq!(orchestrating.len(), base.len() + 3);
	assert_eq!(&orchestrating[..base.len()], base);
	assert_eq!(
		&orchestrating[base.len()..],
		["delegate_task", "swarm_orchestrate", "escalate_blocker"]
	);
}

#[test]
fn the_local_model_ceiling_follows_the_config_flag() {
	// The flag is off by default, so the running model gets the plain local ceiling.
	let local = ModelSpec::Local;
	assert_eq!(model_tool_ceiling(&local), local_ceiling(false));
	assert!(!native_tool_allowed(&local, "swarm_orchestrate"));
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
