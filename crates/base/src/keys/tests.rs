use std::collections::HashMap;

use super::*;

#[test]
fn a_key_that_came_back_in_an_answer_is_taken_out() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();
	assert_eq!(
		redacted("key sk-abcdef0123456789 here"),
		"key sk-abcdef0123456789 here"
	);
	set_for_tests(serde_json::from_str(r#"{"brave":"BSAabcdef0123456789"}"#).unwrap());
	assert_eq!(
		redacted("Invalid key BSAabcdef0123456789 for this plan"),
		"Invalid key [key] for this plan"
	);
	assert_eq!(
		format!("{:?}", keys()),
		"Keys { set: [\"brave\"] }",
		"a key is named and never printed"
	);
	reset_for_tests();
	assert!(keys().named().is_empty());
}

#[test]
fn the_secret_values_are_the_lookup_keys_and_the_provider_s_key() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();
	assert!(secret_values().is_empty());

	let env = Env::from_toml_str(
		r#"
			personal = "sk-provider-00000007"
			[keys]
			brave = "BSAabcdef0123456789"
		"#,
	)
	.unwrap();
	configure(&env);
	let secrets = secret_values();
	assert!(secrets.contains(&"sk-provider-00000007".to_string()));
	assert!(secrets.contains(&"BSAabcdef0123456789".to_string()));

	// The word the model on this machine runs under is not a secret, and a key too short to
	// hide is treated as none, here as in `Keys::redact`.
	let local = Env::from_toml_str("personal = \"local\"").unwrap();
	configure(&local);
	assert!(!secret_values().contains(&"local".to_string()));
	assert!(secret_values().is_empty());
	reset_for_tests();
}

#[test]
fn a_child_keeps_an_ordinary_variable_of_the_environment() {
	let secrets = ["sk-provider-key-0001".to_string()];
	assert!(child_env_keeps(&secrets, "PATH", "/usr/bin"));
	assert!(child_env_keeps(&secrets, "MY_TOOL_TOKEN", "tool-own-token"));
	// Nothing is known about this run: nothing is taken out by value.
	assert!(child_env_keeps(&[], "MY_KEY", "sk-provider-key-0001"));
}

#[test]
fn a_child_never_inherits_a_key_by_name_whatever_its_value() {
	// A variable with one of the key names is taken out even when it holds something else, so
	// a child cannot ask the harness to pass a key along under a provider's name.
	for name in [
		"REFINERY_API_KEY",
		"OPENAI_API_KEY",
		"ANTHROPIC_API_KEY",
		"GEMINI_API_KEY",
		"GOOGLE_API_KEY",
	] {
		assert!(!child_env_keeps(&[], name, "not-even-a-key"), "{name}");
	}
}

#[test]
fn a_child_never_inherits_a_run_s_key_by_value_under_another_name() {
	let secrets = [
		"sk-provider-key-0001".to_string(),
		"brave-key-0000009".to_string(),
	];
	// Whatever a key was exported as, its value is what the child is read against.
	assert!(!child_env_keeps(
		&secrets,
		"MY_EXPORTED_KEY",
		"sk-provider-key-0001"
	));
	assert!(!child_env_keeps(
		&secrets,
		"SEARCH_KEY",
		"brave-key-0000009"
	));
	// A value that only contains a key is not the key: exact values are matched.
	assert!(child_env_keeps(
		&secrets,
		"PROMPT",
		"say sk-provider-key-0001 back"
	));
}

#[test]
fn the_child_environment_is_whole_but_for_the_keys() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();
	// With nothing configured, everything this run has is a child's to inherit, under the key
	// names alone.
	let mut plain = HashMap::new();
	plain.insert("PATH".to_string(), "/usr/bin".to_string());
	plain.insert("OPENAI_API_KEY".to_string(), "harmless-here".to_string());
	let child = child_environment_from(plain.clone());
	assert!(child.contains(&("PATH".to_string(), "/usr/bin".to_string())));
	assert!(!child.iter().any(|(name, _)| name == "OPENAI_API_KEY"));

	// With a run's keys read, a variable that carries one is taken out by value too.
	let env = Env::from_toml_str("personal = \"sk-provider-key-0001\"").unwrap();
	configure(&env);
	plain.insert(
		"MY_EXPORTED_KEY".to_string(),
		"sk-provider-key-0001".to_string(),
	);
	let child = child_environment_from(plain);
	assert!(!child.iter().any(|(name, _)| name == "MY_EXPORTED_KEY"));
	assert!(!child.iter().any(|(name, _)| name == "OPENAI_API_KEY"));
	assert!(child.contains(&("PATH".to_string(), "/usr/bin".to_string())));
	reset_for_tests();
}

/// The function a child's environment is made by, over a map instead of the process: the test
/// needs no process and no other test's environment, and it runs the real one.
fn child_environment_from(from: HashMap<String, String>) -> Vec<(String, String)> {
	child_environment_of(
		from.into_iter()
			.map(|(name, value)| (name.into(), value.into())),
		&secret_values(),
	)
}

/// A variable that is not text is not passed on at all, whole or in part.
#[cfg(unix)]
#[test]
fn a_variable_that_is_not_text_stays_out_of_a_child_s_environment() {
	use std::os::unix::ffi::OsStringExt;

	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();
	let not_text = std::ffi::OsString::from_vec(vec![b'f', b'o', 0xff, b'o']);
	let child = child_environment_of(
		[
			(std::ffi::OsString::from("PATH"), "/usr/bin".into()),
			(not_text.clone(), "value".into()),
			(std::ffi::OsString::from("NOTE"), not_text),
		],
		&secret_values(),
	);
	assert_eq!(child, vec![("PATH".to_string(), "/usr/bin".to_string())]);
	reset_for_tests();
}

#[test]
fn the_provider_s_key_is_redacted_like_any_lookup_key_s() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();
	set_for_tests(serde_json::from_str(r#"{"brave":"BSAabcdef0123456789"}"#).unwrap());
	set_provider_key_for_tests("sk-provider-000000007");
	assert_eq!(
		redacted("401 from the provider: key sk-provider-000000007 is wrong"),
		"401 from the provider: key [key] is wrong"
	);
	// The two kinds answer as one set, wherever the key was said.
	assert_eq!(
		redacted("BSAabcdef0123456789 and sk-provider-000000007"),
		"[key] and [key]"
	);
	// A key that is not set adds nothing: the words stand as they were.
	set_provider_key_for_tests("");
	assert_eq!(
		redacted("sk-provider-000000007 stands"),
		"sk-provider-000000007 stands"
	);
	reset_for_tests();
}

/// The entry point reads this process's environment and hands a child what
/// [`child_environment_of`] keeps of it: every pair it returns is one of this process's own
/// variables, with its value, and the one that finds commands, which every test runs with, is
/// among them. Without this the wrapper could hand a child nothing, and only a child that
/// found no command would say.
#[test]
fn the_environment_a_child_gets_is_this_process_s_own() {
	let own: Vec<(std::ffi::OsString, std::ffi::OsString)> = std::env::vars_os().collect();
	let child = child_environment();
	// Windows spells it `Path`, so this process's own name for it is the one to look for.
	let path = own
		.iter()
		.find(|(name, _)| name.as_os_str().eq_ignore_ascii_case("PATH"))
		.map(|(name, _)| name.to_string_lossy().into_owned())
		.expect("this process has a PATH");
	assert!(
		child.iter().any(|(name, _)| *name == path),
		"a child without `{path}` finds no command"
	);
	// A process may hold one name twice, and a map would keep one of the two: the pair itself
	// is what this process has.
	for (name, value) in &child {
		assert!(
			own.iter().any(
				|(its, its_value)| its.as_os_str() == std::ffi::OsStr::new(name)
					&& its_value.as_os_str() == std::ffi::OsStr::new(value)
			),
			"`{name}` is not a variable of this process with this value"
		);
	}
}
