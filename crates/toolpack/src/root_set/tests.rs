use super::*;

// The switches a lab run installs are process state, and so is a degraded session. These list
// tests and the switch tests of `switches` run in this same binary, and every one of them takes
// the one lock, so no list is ever built under another test's switches or session.
use crate::LIST_TESTS as SERIES;

/// The analysis tools the registry mounts at the root are root tools: `/ach` tells the user
/// to ask for the `ach` tool, the docs tell a run of the model's own to weigh a decision
/// with `decide`, and `watch` keeps a source read again on its own. They ride the ceilings
/// that hold them: the presets and every Custom model see all three, the smallest ceiling
/// stays as it was designed, and the Mayor list keeps its own.
#[test]
fn the_standard_root_list_offers_ach_decide_and_watch_to_the_ceilings_that_hold_them() {
	let _serial = SERIES.lock().unwrap_or_else(|error| error.into_inner());
	let swarm = SwarmConfig::default();
	let models = [
		ModelSpec::Kimi,
		ModelSpec::Glm,
		ModelSpec::Custom("probe".to_string()),
	];
	for model in &models {
		let tools = root_tools(OrchestratorMode::Standard, &swarm, &[], model, true, true);
		for name in ["ach", "decide", "watch"] {
			assert!(
				tools.iter().any(|tool| tool == name),
				"{model:?} is not offered {name}"
			);
		}
	}
	let cheap = root_tools(
		OrchestratorMode::Standard,
		&swarm,
		&[],
		&ModelSpec::Cheap,
		true,
		true,
	);
	for name in ["ach", "decide", "watch"] {
		assert!(!cheap.iter().any(|tool| tool == name), "cheap got {name}");
	}
	for name in ["ach", "decide", "watch"] {
		assert!(
			!MAYOR_NATIVE_TOOL_NAMES.contains(&name),
			"the Mayor list took {name}"
		);
	}
}

/// A tool is offered where the root's list and the model's ceiling both hold it. The model on
/// this machine reaches no pack, so every tool its ceiling names is on the root's list:
/// `image_read` sat mounted and in the ceilings without being offered.
#[test]
fn every_tool_the_model_on_this_machine_may_be_offered_is_on_the_root_list() {
	let _serial = SERIES.lock().unwrap_or_else(|error| error.into_inner());
	for name in profiles::LOCAL {
		assert!(
			ROOT_STANDARD_TOOL_NAMES.contains(name),
			"{name} is in a ceiling and not on the root's list, so it is never offered"
		);
	}
	// The presets are offered it, and the smallest ceiling is not.
	for model in [ModelSpec::Kimi, ModelSpec::Glm] {
		let tools = root_tools(
			OrchestratorMode::Standard,
			&SwarmConfig::default(),
			&[],
			&model,
			true,
			true,
		);
		assert!(
			tools.iter().any(|tool| tool == "image_read"),
			"{model:?} is not offered image_read"
		);
	}
	for model in [ModelSpec::Cheap, ModelSpec::Hy4] {
		let tools = root_tools(
			OrchestratorMode::Standard,
			&SwarmConfig::default(),
			&[],
			&model,
			true,
			true,
		);
		assert!(
			!tools.iter().any(|tool| tool == "image_read"),
			"{model:?} is offered image_read"
		);
	}
}

/// The run's own tools - the scratchpad and the loop log - reach nothing outside the run, so
/// every root is offered them, the Mayor's list holds them, and the model on this machine
/// keeps its ceiling exactly as it was.
#[test]
fn the_run_memory_tools_are_offered_to_the_roots_and_withheld_from_the_local_model() {
	let _serial = SERIES.lock().unwrap_or_else(|error| error.into_inner());
	let swarm = SwarmConfig::default();
	let models = [
		ModelSpec::Kimi,
		ModelSpec::Glm,
		ModelSpec::Cheap,
		ModelSpec::Hy4,
		ModelSpec::Custom("probe".to_string()),
	];
	for model in &models {
		let tools = root_tools(OrchestratorMode::Standard, &swarm, &[], model, true, true);
		for name in ["scratchpad", "ooda"] {
			assert!(
				tools.iter().any(|tool| tool == name),
				"{model:?} is not offered {name}"
			);
		}
	}
	for name in ["scratchpad", "ooda"] {
		assert!(MAYOR_NATIVE_TOOL_NAMES.contains(&name));
		assert!(
			mayor_allowed_tool_names(&swarm).contains(&name.to_string()),
			"the Mayor's names lost {name}"
		);
		assert!(!profiles::LOCAL.contains(&name));
	}
	let local = root_tools(
		OrchestratorMode::Standard,
		&swarm,
		&[],
		&ModelSpec::Local,
		true,
		true,
	);
	for name in ["scratchpad", "ooda"] {
		assert!(!local.iter().any(|tool| tool == name), "{name}");
	}
}

/// `recall` is the notes' read half and is safe for a worker: a bounded read of at most ten
/// notes of 2,000 characters each, out of the one memory file, no key in its path. It rides
/// every root list and ceiling already; what changes is that every pack names it, and the
/// model on this machine still does not.
#[test]
fn the_notes_read_is_offered_where_it_always_was_and_now_in_every_pack_too() {
	let _serial = SERIES.lock().unwrap_or_else(|error| error.into_inner());
	let swarm = SwarmConfig::default();
	for model in [ModelSpec::Kimi, ModelSpec::Cheap, ModelSpec::Local] {
		let tools = root_tools(OrchestratorMode::Standard, &swarm, &[], &model, true, true);
		assert_eq!(
			tools.iter().any(|tool| tool == "recall"),
			model != ModelSpec::Local,
			"{model:?} is offered recall: {}",
			model != ModelSpec::Local
		);
	}
	assert!(MAYOR_NATIVE_TOOL_NAMES.contains(&"recall"));
	assert!(mayor_allowed_tool_names(&swarm).contains(&"recall".to_string()));
}

/// The board is a convoy's surface, not the root's: it is in the ceilings for the workers'
/// sake and in no root list, and the model on this machine holds neither it nor them.
#[test]
fn the_board_tools_reach_every_ceiling_and_no_root_list() {
	let _serial = SERIES.lock().unwrap_or_else(|error| error.into_inner());
	let swarm = SwarmConfig::default();
	for model in [ModelSpec::Kimi, ModelSpec::Cheap, ModelSpec::Local] {
		let tools = root_tools(OrchestratorMode::Standard, &swarm, &[], &model, true, true);
		for name in ["post", "board"] {
			assert!(
				!tools.iter().any(|tool| tool == name),
				"{model:?} was offered {name}"
			);
		}
	}
	for name in ["post", "board"] {
		assert!(
			!ROOT_STANDARD_TOOL_NAMES.contains(&name),
			"the root list took {name}"
		);
		assert!(
			!MAYOR_NATIVE_TOOL_NAMES.contains(&name),
			"the Mayor list took {name}"
		);
		assert!(
			!mayor_allowed_tool_names(&swarm).contains(&name.to_string()),
			"the Mayor's names took {name}"
		);
		assert!(
			!profiles::LOCAL.contains(&name),
			"the local ceiling took {name}"
		);
	}
}

#[test]
fn mayor_allowlist_excludes_direct_write_and_heavy_cargo_tools() {
	let _serial = SERIES.lock().unwrap_or_else(|error| error.into_inner());
	let cfg = SwarmConfig::default();
	let tools = mayor_allowed_tool_names(&cfg);
	assert!(tools.contains(&"swarm_orchestrate".to_string()));
	assert!(tools.contains(&"delegate_task".to_string()));
	assert!(tools.contains(&"read_file".to_string()));
	for forbidden in [
		"write_file",
		"patch_lines",
		"delete_file",
		"cargo_test",
		"cargo_verify",
	] {
		assert!(
			!tools.contains(&forbidden.to_string()),
			"{forbidden} must be withheld"
		);
	}
}

/// A degraded session is offered the repository's tools the way one outside a repository is:
/// through the same gate `root_allowed_tool_names_for_model` asks, so the two ways of running
/// without them cannot drift apart.
#[test]
fn a_degraded_session_is_offered_no_convoy_tool() {
	let _serial = SERIES.lock().unwrap_or_else(|error| error.into_inner());
	let _cleared = ClearOnDrop;
	let swarm = SwarmConfig::default();
	refinery_tools::workspace::repo::degrade_session("test".to_string());

	let tools = root_allowed_tool_names_for_model(
		OrchestratorMode::Standard,
		&swarm,
		&[],
		&ModelSpec::Kimi,
	);
	for name in GIT_REQUIRED_TOOL_NAMES {
		assert!(
			!tools.contains(&(*name).to_string()),
			"a degraded session is offered {name}"
		);
	}

	// The same list answers for the Mayor's allowlist too.
	let tools = root_allowed_tool_names_for_model(
		OrchestratorMode::Mayor,
		&swarm,
		&[],
		&ModelSpec::Kimi,
	);
	for name in GIT_REQUIRED_TOOL_NAMES {
		assert!(
			!tools.contains(&(*name).to_string()),
			"a degraded Mayor is offered {name}"
		);
	}

	// And once the session is not degraded, the tools are offered again.
	refinery_tools::workspace::repo::clear_degraded_for_tests();
	let tools = root_allowed_tool_names_for_model(
		OrchestratorMode::Standard,
		&swarm,
		&[],
		&ModelSpec::Kimi,
	);
	for name in GIT_REQUIRED_TOOL_NAMES {
		assert!(
			tools.contains(&(*name).to_string()),
			"a plain session lost {name}"
		);
	}
}

/// Puts the degraded state back, even when an assert above panicked, so tests run side by
/// side do not see each other's session.
struct ClearOnDrop;

impl Drop for ClearOnDrop {
	fn drop(&mut self) {
		refinery_tools::workspace::repo::clear_degraded_for_tests();
	}
}
