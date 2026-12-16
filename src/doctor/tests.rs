use super::*;

fn place(name: &str, detail: &str, holds: bool) -> KeyPlace {
	KeyPlace {
		name: name.to_string(),
		detail: detail.to_string(),
		holds,
	}
}

/// The five places, none of them holding a key.
fn no_key() -> Vec<KeyPlace> {
	vec![
		place(
			"REFINERY_API_KEY in the environment, then in an env file",
			"not set",
			false,
		),
		place(
			".env.toml in this directory or its parents",
			"no .env.toml here",
			false,
		),
		place(
			"OPENAI_API_KEY, ANTHROPIC_API_KEY or a provider's own key, in the project's env files",
			"no env file here",
			false,
		),
		place(
			"config.toml in your configuration directory, or ~/.env.toml",
			"no config.toml in /cfg",
			false,
		),
		place(
			"OPENAI_API_KEY, ANTHROPIC_API_KEY or a provider's own key, exported",
			"not exported",
			false,
		),
	]
}

/// A machine that answers through an exported key, with the chat model here as well.
fn with_a_key() -> Facts {
	let mut places = no_key();
	places[4].holds = true;
	places[4].detail = "OPENAI_API_KEY".to_string();
	Facts {
		provider: Provider::OpenAi,
		source: "OPENAI_API_KEY".to_string(),
		source_is_project: false,
		model: "gpt-5.4-mini".to_string(),
		endpoint: "api.openai.com".to_string(),
		config_error: None,
		places,
		chosen: Some(4),
		forced_local: None,
		config: Some("/cfg/refinery/config.toml".to_string()),
		config_here: false,
		machine: "62 GB of memory · 2.4 TB free · comfortable up to about 20 GB".to_string(),
		chat: ModelFact {
			id: "lfm2.5-1.2b-instruct",
			title: "LFM2.5-1.2B-Instruct",
			bytes: 730_895_168,
			here: true,
			outstanding: 0,
		},
		models: vec![
			ModelFact {
				id: "lfm2.5-1.2b-instruct",
				title: "LFM2.5-1.2B-Instruct",
				bytes: 730_895_168,
				here: true,
				outstanding: 0,
			},
			ModelFact {
				id: "sd-turbo",
				title: "SD-Turbo",
				bytes: 2_580_060_470,
				here: false,
				outstanding: 2_580_060_470,
			},
		],
		engine: EngineFact {
			path: Some("/cache/refinery/engine/x86_64-linux/mistralrs".to_string()),
			here: true,
			buildable: true,
		},
	}
}

/// A machine with no key at all, and the chat model on it.
fn on_this_machine() -> Facts {
	Facts {
		provider: Provider::Local,
		source: "no API key found".to_string(),
		model: "lfm2.5-1.2b-instruct".to_string(),
		places: no_key(),
		chosen: None,
		..with_a_key()
	}
}

fn text(facts: &Facts) -> String {
	render(facts)
}

#[test]
fn the_user_s_own_file_is_the_fourth_place_the_probe_reports() {
	let facts = on_this_machine();
	assert!(
		facts.places[USER_CONFIG_PLACE].name.contains("config.toml"),
		"the constant names the wrong place: {}",
		facts.places[USER_CONFIG_PLACE].name
	);
}

#[test]
fn a_key_in_hand_is_ready_and_the_report_says_where_it_came_from() {
	let facts = with_a_key();
	assert!(ready(&facts));
	let shown = text(&facts);
	assert!(shown.contains("answering"), "{shown}");
	// The place in use is marked, and the four before it are named with what is there instead.
	assert!(shown.contains(
		"→ OPENAI_API_KEY, ANTHROPIC_API_KEY or a provider's own key, exported — OPENAI_API_KEY"
	));
	assert!(
		shown.contains("· .env.toml in this directory or its parents — no .env.toml here")
	);
	assert!(shown.contains("openai · OPENAI_API_KEY"), "{shown}");
	assert!(shown.contains("nothing to do"), "{shown}");
	assert!(shown.contains("No provider was called"), "{shown}");
}

#[test]
fn a_machine_with_the_model_here_and_no_key_is_ready_too() {
	let facts = on_this_machine();
	assert!(ready(&facts));
	let shown = text(&facts);
	assert!(
		shown.contains("none of them: the model on this machine"),
		"{shown}"
	);
	assert!(shown.contains("● LFM2.5-1.2B-Instruct"), "{shown}");
	assert!(shown.contains("○ SD-Turbo"), "{shown}");
	assert!(shown.contains("not here"), "{shown}");
	assert!(warnings(&facts).is_empty(), "{:?}", warnings(&facts));
}

#[test]
fn the_same_key_in_two_places_is_not_said_to_lose_to_itself() {
	let mut facts = with_a_key();
	// The same exported variable answers among the project's env files and in the
	// environment.
	facts.chosen = Some(2);
	facts.places[2].holds = true;
	facts.places[2].detail = "OPENAI_API_KEY".to_string();
	facts.places[3].holds = false;
	facts.places[4].holds = true;
	facts.places[4].detail = "OPENAI_API_KEY".to_string();
	let said = warnings(&facts);
	assert!(
		said.iter().all(|line| !line.contains("is not used")),
		"{said:?}"
	);
	// Another key behind it is still said.
	facts.places[4].detail = "ANTHROPIC_API_KEY".to_string();
	assert!(
		warnings(&facts)
			.iter()
			.any(|line| line.contains("is not used"))
	);
}

#[test]
fn a_key_that_loses_to_an_earlier_one_is_said() {
	let mut facts = with_a_key();
	// The environment holds one, which is read first, and the user's file holds another.
	facts.places[0].holds = true;
	facts.places[0].detail = "REFINERY_API_KEY".to_string();
	facts.chosen = Some(0);
	facts.places[USER_CONFIG_PLACE].holds = true;
	facts.places[USER_CONFIG_PLACE].detail = "~/.config/refinery/config.toml".to_string();
	let said = warnings(&facts);
	assert!(
		said.iter().any(|line| line.contains("is not used")
			&& line.contains("config.toml")
			&& line.contains("REFINERY_API_KEY in the environment")),
		"{said:?}"
	);
}

#[test]
fn no_key_and_no_model_is_not_ready_and_says_what_to_run() {
	let mut facts = on_this_machine();
	facts.chat.here = false;
	facts.chat.outstanding = facts.chat.bytes;
	facts.models[0].here = false;
	facts.models[0].outstanding = facts.models[0].bytes;
	assert!(!ready(&facts));
	let shown = text(&facts);
	assert!(shown.contains("refinery doctor --fetch"), "{shown}");
	assert!(shown.contains("nothing can answer yet"), "{shown}");
	assert!(shown.contains("731 MB"), "{shown}");
}

#[test]
fn a_platform_with_no_engine_build_says_a_key_is_the_only_way() {
	let mut facts = on_this_machine();
	facts.engine.here = false;
	facts.engine.buildable = false;
	assert!(!ready(&facts));
	let shown = text(&facts);
	assert!(shown.contains("no build for this platform"), "{shown}");
	assert!(shown.contains("a key is the only way to answer"), "{shown}");
}

#[test]
fn an_engine_that_is_only_fetched_on_the_first_start_is_ready() {
	let mut facts = on_this_machine();
	facts.engine.here = false;
	assert!(ready(&facts));
	assert!(text(&facts).contains("fetched on the first start"));
}

#[test]
fn a_configuration_that_does_not_read_is_not_ready_and_says_why() {
	let mut facts = with_a_key();
	facts.config_error = Some("invalid config at '/cfg/refinery/config.toml'".to_string());
	assert!(!ready(&facts));
	assert!(text(&facts).contains("the configuration did not read"));
}

#[test]
fn a_key_found_beside_a_forced_local_model_is_said() {
	let mut facts = on_this_machine();
	facts.places[4].holds = true;
	facts.places[4].detail = "OPENAI_API_KEY".to_string();
	facts.forced_local = Some("REFINERY_PROVIDER=local".to_string());
	let said = warnings(&facts);
	assert!(
		said.iter()
			.any(|line| line.contains("REFINERY_PROVIDER=local")),
		"{said:?}"
	);
	assert!(text(&facts).contains("asked for by REFINERY_PROVIDER=local"));
}

#[test]
fn the_report_marks_the_one_chat_model_that_answers() {
	let facts = on_this_machine();
	let shown = text(&facts);
	assert_eq!(shown.matches("· answers").count(), 1, "{shown}");
	assert!(shown.contains("here · answers"), "{shown}");
}

#[test]
fn a_model_that_came_down_half_way_says_how_far_it_got() {
	let mut facts = on_this_machine();
	facts.models[1].outstanding = facts.models[1].bytes / 2;
	assert!(text(&facts).contains("1.3 GB of it came down"));
}

#[test]
fn the_report_is_written_as_one_piece_with_a_newline_on_every_line() {
	let facts = with_a_key();
	let shown = render(&facts);
	assert!(shown.ends_with('\n'), "the last line has no newline");
	assert_eq!(shown.lines().count(), report(&facts).len());
	assert!(
		!shown.contains("\n\n\n"),
		"a blank line was doubled: {shown}"
	);
}

#[test]
fn the_report_opens_with_what_the_machine_has() {
	let facts = with_a_key();
	let shown = text(&facts);
	assert!(
		shown.contains("62 GB of memory · 2.4 TB free · comfortable up to about 20 GB"),
		"{shown}"
	);
	// The machine is said before anything is judged against it: the fits of the models are
	// estimates read from this line.
	let machine = shown
		.find("62 GB of memory")
		.expect("the machine's line is in the report");
	let answering = shown
		.find("answering")
		.expect("the report says what it answers through");
	assert!(machine < answering, "{shown}");
}

#[test]
fn the_headline_is_the_one_line_setup_opens_with() {
	assert_eq!(
		headline(&with_a_key()),
		"answering openai · OPENAI_API_KEY · model gpt-5.4-mini"
	);
}

#[test]
fn the_report_names_where_requests_are_sent_and_marks_a_project_file() {
	let facts = with_a_key();
	assert!(
		text(&facts).contains("endpoint      api.openai.com"),
		"the report says where the model's requests are sent: {}",
		text(&facts)
	);

	let mut project = facts.clone();
	project.source = "./.env.toml".to_string();
	project.source_is_project = true;
	project.endpoint = "gateway.example.test · this project's configuration".to_string();
	let shown = text(&project);
	assert!(
		shown.contains("gateway.example.test · this project's configuration"),
		"the endpoint a project file chose is marked: {shown}"
	);
	assert!(
		warnings(&project)
			.iter()
			.any(|warning| warning.contains("./.env.toml")
				&& warning.contains("project's own file")),
		"the report points at a credential that comes from the project's own file: {:?}",
		warnings(&project)
	);
	assert!(warnings(&facts).is_empty(), "{:?}", warnings(&facts));
}
