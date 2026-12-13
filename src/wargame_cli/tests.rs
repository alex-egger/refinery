use super::*;

/// The words the command takes are checked before the memory file is opened, so a mistyped
/// command in a test never touches one.
#[test]
fn the_arguments_are_checked_before_any_file_is_opened() {
	for args in [
		vec![],
		vec!["show".to_string()],
		vec!["show".to_string(), "1".to_string(), "extra".to_string()],
		vec![
			"show".to_string(),
			"1".to_string(),
			"--json".to_string(),
			"more".to_string(),
		],
		vec!["export".to_string(), "1".to_string()],
		vec!["play".to_string()],
	] {
		assert_eq!(run_wargame_cli(&args), ExitCode::FAILURE, "{args:?}");
	}
	assert_eq!(run_wargame_cli(&["--help".to_string()]), ExitCode::SUCCESS);
}

/// `show` takes the JSON flag and nothing else after the game's name; the flag is read
/// without opening the memory file, so this says nothing about a game that is not there.
#[test]
fn show_takes_the_json_flag_and_nothing_else() {
	let show = |extra: Option<&str>| {
		let mut args = vec!["show".to_string(), "1".to_string()];
		args.extend(extra.map(str::to_string));
		args
	};
	assert!(wants_json(&show(Some("--json"))));
	assert!(!wants_json(&show(None)));
	assert_eq!(run_wargame_cli(&show(Some("--jsonx"))), ExitCode::FAILURE);
	assert_eq!(run_wargame_cli(&show(Some("extra"))), ExitCode::FAILURE);
}
