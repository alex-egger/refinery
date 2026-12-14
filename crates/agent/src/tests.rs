#[test]
fn the_model_on_this_machine_is_told_of_pictures_the_way_its_tools_are() {
	let after = "\n\nA tool's result arrives";
	let (tools, rest) = LOCAL_SYSTEM_PROMPT
		.split_once(after)
		.expect("the prompt's shape");
	// The tool that reads a picture goes with the other tools: the vision model it needs is
	// fetched on the first call, so the line does not depend on what is on this machine.
	assert_eq!(
		local_prompt(),
		format!("{tools}\n{LOCAL_SEEING}{after}{rest}")
	);
}
use super::{
	LOCAL_SEEING, LOCAL_SYSTEM_PROMPT, NO_GIT_SECTION, SYSTEM_PROMPT,
	compose_orchestrator_prompt, local_prompt, session_prompt_for,
};
use refinery_base::dotenv::Env;
use refinery_base::{OrchestratorMode, SwarmConfig};
use refinery_swarm::MAYOR_SYSTEM_PROMPT;
use refinery_toolpack::native_count;

#[test]
fn the_model_on_this_machine_gets_the_short_prompt_and_no_git_gets_a_note() {
	let local = Env::from_toml_str("provider = \"local\"").unwrap();
	// The short contract, with its line about pictures; no git note on this one.
	assert_eq!(session_prompt_for(&local, true), local_prompt());
	assert_eq!(session_prompt_for(&local, false), local_prompt());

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
fn rebuild_prompt_composition_keeps_the_base_and_the_mode_it_started_in() {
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
			prompt.contains("swarm_orchestrate(action: 'config'"),
			"the way to switch modes lost in {mode:?}"
		);
		assert_eq!(
			prompt.contains(MAYOR_SYSTEM_PROMPT),
			mode == OrchestratorMode::Mayor,
			"the Mayor contract belongs only in a mayor prompt ({mode:?})"
		);
	}
	let standard = compose_orchestrator_prompt(&SwarmConfig::default());
	assert!(
		standard.contains("mode: 'mayor'"),
		"a standard prompt must say how to switch"
	);
	let mayor = SwarmConfig {
		mode: OrchestratorMode::Mayor,
		..SwarmConfig::default()
	};
	assert!(compose_orchestrator_prompt(&mayor).contains("Startup mode: `mayor`"));
}
