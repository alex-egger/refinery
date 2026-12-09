use std::process::Command;

fn run(args: &[&str]) -> std::process::Output {
	Command::new(env!("CARGO_BIN_EXE_refinery"))
		.args(args)
		.output()
		.expect("run refinery wargame")
}

#[test]
fn help_is_available_without_credentials_or_a_file() {
	let output = run(&["wargame", "--help"]);
	assert!(
		output.status.success(),
		"{}",
		String::from_utf8_lossy(&output.stderr)
	);
	let help = String::from_utf8_lossy(&output.stdout);
	// The games a run kept are read under flags now, beside the state that starts one.
	for expected in [
		"--list",
		"--show <ID|SLUG>",
		"--export <ID|SLUG> <FILE>",
		"--scenario <SCENARIO>",
		"--turns <TURNS>",
		"--auto",
		"--dry-run",
	] {
		assert!(
			help.contains(expected),
			"{expected} is not in the help: {help}"
		);
	}

	// The whole command's help names it too.
	let top = run(&["--help"]);
	assert!(top.status.success());
	let front = String::from_utf8_lossy(&top.stdout);
	assert!(front.contains("wargame"), "{front}");
}

#[test]
fn a_mistyped_command_is_refused_before_any_file_is_opened() {
	// A word that is not a flag is refused by the command line, before anything is opened.
	let output = run(&["wargame", "play"]);
	assert!(!output.status.success());
	let error = String::from_utf8_lossy(&output.stderr);
	assert!(error.contains("unexpected argument 'play'"), "{error}");

	// The state itself opens nothing to say what it would pre-run.
	let dry = run(&["wargame", "--dry-run"]);
	assert!(dry.status.success());
	assert_eq!(String::from_utf8_lossy(&dry.stdout).trim(), "/wargame");
	let game = run(&[
		"wargame",
		"--scenario",
		"strait",
		"--turns",
		"3",
		"--dry-run",
	]);
	assert!(game.status.success());
	assert_eq!(
		String::from_utf8_lossy(&game.stdout).trim(),
		"/wargame strait --turns 3"
	);
}
