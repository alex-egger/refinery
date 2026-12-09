#[test]
fn the_model_on_this_machine_is_told_of_pictures_the_way_its_tools_are() {
	let after = "\n\nA tool's result arrives";
	let (tools, rest) = LOCAL_SYSTEM_PROMPT
		.split_once(after)
		.expect("the prompt's shape");
	// With a vision model beside it, the tool that reads a picture goes with the other tools.
	assert_eq!(
		local_prompt_for(true),
		format!("{tools}\n{LOCAL_SEEING}{after}{rest}")
	);
	// Without one, a line goes in the same place that says it cannot see a picture.
	assert_eq!(
		local_prompt_for(false),
		format!("{tools}\n{LOCAL_BLIND}{after}{rest}")
	);
}
use super::{
	LOCAL_BLIND, LOCAL_SEEING, LOCAL_SYSTEM_PROMPT, NO_GIT_SECTION, SYSTEM_PROMPT,
	compose_orchestrator_prompt, local_prompt_for, session_prompt_for,
};
use crate::{
	catalog::native_count,
	dotenv::Env,
	swarm::{MAYOR_SYSTEM_PROMPT, OrchestratorMode, SwarmConfig},
};

#[test]
fn the_model_on_this_machine_gets_the_short_prompt_and_no_git_gets_a_note() {
	let local = Env::from_toml_str("provider = \"local\"").unwrap();
	// The short contract, with its line about pictures; no git note on this one.
	assert_eq!(session_prompt_for(&local, true), local_prompt_for(false));
	assert_eq!(session_prompt_for(&local, false), local_prompt_for(false));

	let cloud = Env::from_toml_str("personal = \"sk-ok\"").unwrap();
	let with_git = session_prompt_for(&cloud, true);
	assert!(with_git.contains(SYSTEM_PROMPT));
	assert!(!with_git.contains("No git repository"));
	let without_git = session_prompt_for(&cloud, false);
	assert!(without_git.starts_with(&with_git));
	assert!(without_git.ends_with(NO_GIT_SECTION));
}

#[test]
fn the_card_counts_the_native_tools_a_model_can_call() {
	let names: Vec<String> = ["read_file", "write_file", "mcp__x__y", "grep"]
		.iter()
		.map(|name| name.to_string())
		.collect();
	assert_eq!(native_count(&names), 3);
	assert_eq!(native_count(&[]), 0);
}

#[test]
fn rebuild_prompt_composition_keeps_both_contracts_in_every_mode() {
	// Pure composition: no global config writes, so this cannot race other tests.
	for mode in [OrchestratorMode::Standard, OrchestratorMode::Mayor] {
		let prompt = compose_orchestrator_prompt(&SwarmConfig {
			mode,
			..SwarmConfig::default()
		});
		assert!(
			prompt.contains(SYSTEM_PROMPT),
			"base contract lost in {mode:?}"
		);
		assert!(
			prompt.contains("# Conditional Mayor / Meta-Orchestrator Contract"),
			"conditional contract lost in {mode:?}"
		);
		assert!(
			prompt.contains(MAYOR_SYSTEM_PROMPT),
			"Mayor rules lost in {mode:?}"
		);
		assert!(prompt.contains(&format!("Startup mode: `{}`", mode.as_str())));
	}
}
