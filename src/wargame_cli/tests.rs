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

/// The commands are read from their words alone, so nothing here opens the memory file.
#[test]
fn the_commands_are_read_from_their_words() {
	assert_eq!(command(&["list".to_string()]), Some(Command::List));
	assert_eq!(
		command(&["export".to_string(), "1".to_string(), "a.md".to_string()]),
		Some(Command::Export {
			game: "1".to_string(),
			file: "a.md".to_string()
		})
	);
	assert_eq!(command(&["show".to_string()]), None);
	assert_eq!(command(&["play".to_string()]), None);
}

/// `show` takes the JSON flag and nothing else after the game's name.
#[test]
fn show_takes_the_json_flag_and_nothing_else() {
	let show = |extra: Option<&str>| {
		let mut args = vec!["show".to_string(), "1".to_string()];
		args.extend(extra.map(str::to_string));
		args
	};
	assert_eq!(
		command(&show(Some("--json"))),
		Some(Command::Show {
			game: "1".to_string(),
			json: true
		})
	);
	assert_eq!(
		command(&show(None)),
		Some(Command::Show {
			game: "1".to_string(),
			json: false
		})
	);
	assert_eq!(command(&show(Some("--jsonx"))), None);
	assert_eq!(command(&show(Some("extra"))), None);
}
