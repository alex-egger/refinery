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
	assert!(help.contains("refinery wargame list"), "{help}");
	assert!(help.contains("export <id|slug> <file>"), "{help}");
	assert!(help.contains("show <id|slug>"), "{help}");

	// The whole command's help names it too.
	let top = run(&["--help"]);
	assert!(top.status.success());
	assert!(
		String::from_utf8_lossy(&top.stdout).contains("refinery wargame --help"),
		"{}",
		String::from_utf8_lossy(&top.stdout)
	);
}

#[test]
fn a_mistyped_command_is_refused_before_any_file_is_opened() {
	let output = run(&["wargame"]);
	assert!(!output.status.success());
	assert!(
		String::from_utf8_lossy(&output.stderr).contains("refinery wargame"),
		"{}",
		String::from_utf8_lossy(&output.stderr)
	);
	let output = run(&["wargame", "play"]);
	assert!(!output.status.success());
}
