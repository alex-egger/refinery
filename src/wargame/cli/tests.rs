use super::*;

/// The words the command takes are checked before the memory file is opened, so a mistyped
/// command in a test never touches one.
#[test]
fn the_arguments_are_checked_before_any_file_is_opened() {
	for args in [
		vec![],
		vec!["show".to_string()],
		vec!["show".to_string(), "1".to_string(), "extra".to_string()],
		vec!["export".to_string(), "1".to_string()],
		vec!["play".to_string()],
	] {
		assert_eq!(run(&args), ExitCode::FAILURE, "{args:?}");
	}
	assert_eq!(run(&["--help".to_string()]), ExitCode::SUCCESS);
}
