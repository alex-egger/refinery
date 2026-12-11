//! Tests for the probe: the places it reads, the order it reads them in, and what it says
//! about a place that holds nothing.

use super::*;

use super::super::config::normalize_table;

fn table(src: &str) -> toml::Table {
	normalize_table(toml::from_str(src).unwrap())
}

fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
	pairs
		.iter()
		.map(|(k, v)| (k.to_string(), v.to_string()))
		.collect()
}

#[test]
fn every_place_is_read_in_the_order_the_loader_reads_them() {
	let project = table("personal = \"project\"");
	let user = table("personal = \"user\"");
	let dotenv = vars(&[("OPENAI_API_KEY", "file-openai")]);
	let exported = vars(&[("ANTHROPIC_API_KEY", "exported-anthropic")]);
	let probe = probe_in(
		Some(("./.env.toml", &project)),
		Some(("~/.config/refinery/config.toml", &user)),
		Some(("./.env", &dotenv)),
		&exported,
		"~/.config/refinery".to_string(),
	);
	assert_eq!(probe.places.len(), 5);
	// Nothing here names REFINERY_API_KEY, and every other place holds one.
	let holds: Vec<bool> = probe.places.iter().map(|place| place.holds).collect();
	assert_eq!(holds, [false, true, true, true, true]);
	// The project's file is read before the user's, and a .env before what the shell exported.
	assert_eq!(probe.chosen, Some(1));
	assert_eq!(probe.places[1].detail, "./.env.toml");
	assert_eq!(probe.places[3].detail, "~/.config/refinery/config.toml");
	assert_eq!(probe.places[4].detail, "ANTHROPIC_API_KEY");
	assert!(probe.forced_local.is_none());
}

#[test]
fn a_place_that_holds_nothing_says_what_is_there_instead() {
	let none = HashMap::new();
	let probe = probe_in(None, None, None, &none, "/cfg".to_string());
	assert_eq!(probe.chosen, None);
	assert!(probe.places.iter().all(|place| !place.holds));
	assert_eq!(probe.places[0].detail, "not set");
	assert_eq!(probe.places[1].detail, "no .env.toml here");
	assert_eq!(probe.places[2].detail, "no .env here");
	assert!(probe.places[3].detail.contains("/cfg"));
	assert_eq!(probe.places[4].detail, "not exported");
}

#[test]
fn an_exported_key_is_found_before_the_user_s_file_and_after_the_project_s() {
	let project = table("personal = \"project\"");
	let user = table("personal = \"user\"");
	let exported = vars(&[("REFINERY_API_KEY", "exported")]);
	let probe = probe_in(
		Some(("./.env.toml", &project)),
		Some(("~/.config/refinery/config.toml", &user)),
		None,
		&exported,
		"/cfg".to_string(),
	);
	assert_eq!(probe.chosen, Some(0));
	// The two files hold keys that are not the one in use, and stay visible for that.
	assert!(probe.places[1].holds && probe.places[3].holds);
}

#[test]
fn a_file_that_names_the_local_provider_takes_the_key_out_of_the_running() {
	let user = table("personal = \"user\"\nprovider = \"local\"");
	let none = HashMap::new();
	let probe = probe_in(
		None,
		Some(("~/.config/refinery/config.toml", &user)),
		None,
		&none,
		"/cfg".to_string(),
	);
	// The key is still there, and still not used.
	assert!(probe.places[3].holds);
	assert_eq!(probe.chosen, None);
	assert!(
		probe
			.forced_local
			.as_deref()
			.is_some_and(|why| why.contains("provider = local")),
		"{probe:?}"
	);
}

#[test]
fn an_exported_provider_local_is_enough_to_ask_for_the_machine_model() {
	let exported = vars(&[
		("OPENAI_API_KEY", "exported"),
		("REFINERY_PROVIDER", "local"),
	]);
	let probe = probe_in(None, None, None, &exported, "/cfg".to_string());
	assert!(probe.places[4].holds);
	assert_eq!(probe.chosen, None);
	assert_eq!(
		probe.forced_local.as_deref(),
		Some("REFINERY_PROVIDER=local")
	);
}

#[test]
fn a_dotenv_file_holding_neither_ambient_key_says_so() {
	let dotenv = vars(&[("REFINERY_API_KEY", "refinery")]);
	let none = HashMap::new();
	let probe = probe_in(
		None,
		None,
		Some(("./.env", &dotenv)),
		&none,
		"/cfg".to_string(),
	);
	assert_eq!(probe.chosen, Some(0));
	assert_eq!(probe.places[0].detail, "REFINERY_API_KEY in ./.env");
	assert_eq!(probe.places[2].detail, "./.env holds neither");
}
