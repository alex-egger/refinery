use super::*;
use crate::wargame::scenario;

/// A session with a key: an OpenAI-shaped provider, and a model of its own.
fn hosted() -> Env {
	Env::from_toml_str(
		"personal = \"sk-test\"\nprovider = \"compatible\"\nor_url = \"https://gateway.example/v1\"\n\
		 model = \"kimi\"\n",
	)
	.expect("a hosted configuration")
}

/// A session with no key at all: the model on this machine answers it.
fn on_this_machine() -> Env {
	Env::from_toml_str("provider = \"local\"\nmodel = \"local\"\n")
		.expect("a local configuration")
}

/// A scenario of two sides, the first of which may name a model for itself. Two, because a
/// scenario with one is refused before a game is played.
fn scenario_with(side_model: Option<&str>) -> Scenario {
	let model = side_model
		.map(|name| format!("model = \"{name}\"\n"))
		.unwrap_or_default();
	scenario::parse(&format!(
		"title = \"The Test Strait\"\nturns = 1\nsituation = \"A strait.\"\n\
		 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Move it.\"\ncan = \"Ships.\"\n\
		 cannot = \"No strikes.\"\nprivate = \"Yours.\"\n{model}\
		 [sides.red]\nname = \"Redfleet\"\nobjective = \"Hold it.\"\ncan = \"Ships.\"\n\
		 cannot = \"No strikes.\"\nprivate = \"Theirs.\"\n"
	))
	.expect("a valid scenario")
}

#[test]
fn no_choice_runs_the_game_as_the_session_does() {
	let env = hosted();
	assert_eq!(game_env(None, &env).expect("no choice"), env);
	assert_eq!(game_env(Some("  "), &env).expect("a blank choice"), env);
}

#[test]
fn local_answers_from_this_machine_and_carries_no_key() {
	let game = game_env(Some("local"), &hosted()).expect("a local game");
	assert!(is_local(&game));
	assert_eq!(game.provider, Provider::Local);
	assert_eq!(game.model, ModelSpec::Local);
	assert_eq!(game.base_url, local::base_url());
	assert!(game.api_key.is_empty(), "a local game carries no key");
	// The address is this machine's, so a request has nowhere else to go.
	assert!(
		game.base_url.starts_with("http://127.0.0.1:"),
		"{}",
		game.base_url
	);
}

#[test]
fn a_named_model_runs_on_the_sessions_provider() {
	let session = hosted();
	let game = game_env(Some("glm"), &session).expect("a named model");
	assert_eq!(game.model, ModelSpec::Glm);
	assert_eq!(game.provider, session.provider);
	assert_eq!(game.base_url, session.base_url);
	assert_eq!(game.api_key, session.api_key);
	assert!(!is_local(&game));
}

#[test]
fn a_hosted_model_is_refused_on_a_session_that_cannot_reach_one() {
	let refused =
		game_env(Some("glm"), &on_this_machine()).expect_err("nothing here serves it");
	assert!(refused.contains("glm"), "{refused}");
	assert!(refused.contains("local"), "{refused}");
	// The same session can still play a game on the machine it has.
	assert!(is_local(
		&game_env(Some("local"), &on_this_machine()).expect("a local game")
	));
}

#[test]
fn a_removed_preset_is_refused_in_words() {
	let refused = game_env(Some("flash"), &hosted()).expect_err("a removed preset");
	assert!(refused.contains("flash"), "{refused}");
}

#[test]
fn a_side_may_name_a_model_a_hosted_game_can_reach() {
	check_scenario(&scenario_with(Some("cheap")), &hosted())
		.expect("a hosted game reaches it");
	check_scenario(&scenario_with(None), &hosted()).expect("no name is the game's own");
}

#[test]
fn a_side_naming_a_hosted_model_is_refused_inside_a_local_game() {
	let local = game_env(Some("local"), &hosted()).expect("a local game");
	let refused = check_scenario(&scenario_with(Some("cheap")), &local)
		.expect_err("a local game cannot reach a hosted model");
	assert!(refused.contains("blue"), "{refused}");
	assert!(refused.contains("cheap"), "{refused}");
	// A side may still name the model on this machine, and a side that names none is fine.
	check_scenario(&scenario_with(Some("local")), &local).expect("the machine's own model");
	check_scenario(&scenario_with(None), &local).expect("no name is the game's own");
}

#[test]
fn a_side_naming_a_model_that_cannot_be_run_is_refused() {
	let refused = check_scenario(&scenario_with(Some("flash")), &hosted())
		.expect_err("a removed preset");
	assert!(refused.contains("blue"), "{refused}");
	assert!(refused.contains("flash"), "{refused}");
}
