use std::{
	fs,
	path::{Path, PathBuf},
	sync::atomic::{AtomicUsize, Ordering},
};

use refinery_base::PermissionClass;

use super::*;
use crate::permissions::{Group, Rule, answered, forget, rule_for, rules_turn};

static WORKSPACE_COUNTER: AtomicUsize = AtomicUsize::new(1);

/// A workspace of one's own: the run-state layout a git repository resolves to, without asking
/// git for one, so a test never writes into the repository it runs in.
fn a_workspace() -> PathBuf {
	let id = WORKSPACE_COUNTER.fetch_add(1, Ordering::Relaxed);
	let dir =
		std::env::temp_dir().join(format!("refinery-grants-{}-{}", std::process::id(), id));
	let _ = fs::remove_dir_all(&dir);
	fs::create_dir_all(dir.join("loop")).expect("workspace loop dir");
	dir
}

fn grants_file(workspace: &Path) -> PathBuf {
	workspace.join("loop").join(GRANTS_FILE_NAME)
}

/// Wipe the answers and grants a test left behind, so the next one starts from the default.
fn reset_rules() {
	forget(&Group::All);
	rules::apply_kept(Vec::new());
	assert!(
		answered().is_empty() && rules::kept().is_empty(),
		"the rules a test inherits should already be clean"
	);
}

#[test]
fn a_grant_is_written_and_read_back_after_the_rules_are_reloaded() {
	let _turn = rules_turn();
	reset_rules();
	let workspace = a_workspace();
	let file = grants_file(&workspace);

	always_in(&file, "grep").expect("the grant is kept");
	always_in(&file, "web_fetch").expect("the grant is kept");
	assert_eq!(
		rule_for("grep", PermissionClass::Read),
		Rule::Allow,
		"a kept grant allows the tool now"
	);

	// The rules forget everything, the way a restart does: the run's answers are gone, and the
	// file is read back in.
	forget(&Group::All);
	rules::apply_kept(Vec::new());
	assert_eq!(rule_for("grep", PermissionClass::Read), Rule::Ask);
	let read_back = read(&file).expect("the grant file reads back");
	assert_eq!(read_back, vec!["grep", "web_fetch"]);
	rules::apply_kept(read_back);
	assert_eq!(rule_for("grep", PermissionClass::Read), Rule::Allow);
	assert_eq!(rule_for("web_fetch", PermissionClass::Network), Rule::Allow);
	assert_eq!(rule_for("write_file", PermissionClass::Write), Rule::Ask);
	assert_eq!(rules::kept(), vec!["grep", "web_fetch"]);

	// Taking one back is written too.
	take_back_in(&file, "grep").expect("the grant is taken back");
	assert_eq!(
		read(&file).expect("the file reads back"),
		vec!["web_fetch"],
		"the file no longer names the tool"
	);
	assert_eq!(rule_for("grep", PermissionClass::Read), Rule::Ask);
	reset_rules();
	let _ = fs::remove_dir_all(&workspace);
}

#[test]
fn shell_is_never_written_into_the_grant_file() {
	let _turn = rules_turn();
	reset_rules();
	let workspace = a_workspace();
	let file = grants_file(&workspace);
	assert!(
		always_in(&file, "shell").is_err(),
		"a shell grant is refused"
	);
	// A grant that is already kept does not pull the shell in either.
	always_in(&file, "grep").expect("the grant is kept");
	assert!(always_in(&file, "shell").is_err());
	let bytes = fs::read_to_string(&file).expect("the file is read");
	assert!(!bytes.contains("shell"), "the bytes are: {bytes}");
	assert_eq!(read(&file).expect("the file reads back"), vec!["grep"]);
	reset_rules();
	let _ = fs::remove_dir_all(&workspace);
}

#[test]
fn a_second_workspaces_grants_do_not_apply() {
	let _turn = rules_turn();
	reset_rules();
	let first = a_workspace();
	let second = a_workspace();
	always_in(&grants_file(&first), "grep").expect("the first workspace keeps grep");
	always_in(&grants_file(&first), "web_fetch").expect("the first workspace keeps web_fetch");

	// The second workspace resolves to its own run-state directory, and starts with no answers
	// of its own: its rules read its own file, and the first workspace's grants are not in them.
	forget(&Group::All);
	rules::apply_kept(Vec::new());
	let its_own = read(&grants_file(&second)).expect("its own file");
	assert!(its_own.is_empty());
	rules::apply_kept(its_own);
	assert_eq!(rule_for("grep", PermissionClass::Read), Rule::Ask);
	assert_eq!(rule_for("web_fetch", PermissionClass::Network), Rule::Ask);

	// The first workspace's grants still hold in its own file.
	assert_eq!(
		read(&grants_file(&first)).expect("its own file"),
		vec!["grep", "web_fetch"]
	);
	reset_rules();
	let _ = fs::remove_dir_all(&first);
	let _ = fs::remove_dir_all(&second);
}

#[test]
fn a_malformed_file_applies_nothing_and_names_the_line() {
	let _turn = rules_turn();
	reset_rules();
	let workspace = a_workspace();
	let file = grants_file(&workspace);
	fs::write(
		&file,
		"[\n  \"grep\",\n  \"write_file\"\n  \"web_fetch\"\n]\n",
	)
	.expect("a file with a missing comma");
	rules::apply_kept(Vec::new());

	let error = read(&file).expect_err("a missing comma is refused");
	assert!(
		error.to_string().contains("line 4"),
		"the refusal names the line: {error}"
	);
	// Nothing from it is applied: the rules carry on without it.
	assert!(rules::kept().is_empty());
	assert_eq!(rule_for("grep", PermissionClass::Read), Rule::Ask);
	assert_eq!(rule_for("write_file", PermissionClass::Write), Rule::Ask);

	// A file that parses but does not hold tool names is refused by the line too.
	fs::write(&file, "[\n  \"grep\",\n  \"grep pattern\"\n]\n")
		.expect("a file with an argument");
	let error = read(&file).expect_err("an argument is not a tool name");
	assert!(
		error.to_string().contains("line 3"),
		"the refusal names the line: {error}"
	);
	assert!(rules::kept().is_empty());

	// A file that names the shell is refused wherever it sits.
	fs::write(&file, "[\n  \"write_file\",\n  \"shell\"\n]\n").expect("a file with the shell");
	let error = read(&file).expect_err("the shell cannot be kept");
	assert!(
		error.to_string().contains("line 3") && error.to_string().contains("shell"),
		"the refusal names the line: {error}"
	);
	assert!(rules::kept().is_empty());
	let _ = fs::remove_dir_all(&workspace);
}

#[test]
fn a_refused_file_is_named_once_on_the_first_prompt() {
	let _turn = rules_turn();
	reset_rules();
	let workspace = a_workspace();
	let file = grants_file(&workspace);
	fs::write(&file, "not json at all\n").expect("a broken file");

	let error = load_from(&file).expect_err("a broken file is refused");
	assert!(error.to_string().contains("parsed"), "{error}");
	let named = take_notice().expect("the refusal is held for the first prompt");
	assert!(
		named.contains(file.display().to_string().as_str()),
		"{named}"
	);
	assert!(named.contains("none of them is applied"), "{named}");
	assert!(take_notice().is_none(), "the refusal is named once");
	let _ = fs::remove_dir_all(&workspace);
}

#[test]
fn kept_grants_that_apply_are_announced_once() {
	let _turn = rules_turn();
	reset_rules();
	let workspace = a_workspace();
	let file = grants_file(&workspace);
	always_in(&file, "grep").expect("the grant is kept");
	always_in(&file, "web_fetch").expect("the grant is kept");

	// A restart forgets the run's answers and reads the file back in; what applies is said
	// once, with the tools it covers, and without a path or anything else in it.
	forget(&Group::All);
	rules::apply_kept(Vec::new());
	let read_back = load_from(&file).expect("the file loads");
	assert_eq!(read_back, vec!["grep", "web_fetch"]);
	let announced = take_notice().expect("the grants that apply are announced");
	assert!(
		announced.contains("grep") && announced.contains("web_fetch"),
		"{announced}"
	);
	assert!(
		!announced.contains(file.display().to_string().as_str()) && !announced.contains('/'),
		"the announcement names tools, not a path: {announced}"
	);
	assert!(take_notice().is_none(), "the announcement is made once");

	// No grants, nothing announced.
	fs::write(&file, "[]\n").expect("an empty file");
	assert!(load_from(&file).expect("the empty file loads").is_empty());
	assert!(take_notice().is_none(), "an empty file announces nothing");

	reset_rules();
	let _ = fs::remove_dir_all(&workspace);
}

#[cfg(unix)]
#[test]
fn the_grant_file_and_its_directory_are_private() {
	use std::os::unix::fs::PermissionsExt;

	let _turn = rules_turn();
	reset_rules();
	// A workspace whose run-state directory does not exist yet: the harness creates it, and
	// the mode it is created with is the point.
	let id = WORKSPACE_COUNTER.fetch_add(1, Ordering::Relaxed);
	let workspace = std::env::temp_dir().join(format!(
		"refinery-grants-modes-{}-{}",
		std::process::id(),
		id
	));
	let _ = fs::remove_dir_all(&workspace);
	fs::create_dir_all(&workspace).expect("workspace root");
	let file = grants_file(&workspace);
	let mode = |path: &Path| fs::metadata(path).expect("metadata").permissions().mode();

	always_in(&file, "grep").expect("the grant is kept");
	assert_eq!(
		mode(&file) & 0o777,
		0o600,
		"only its owner reads the grant file"
	);
	assert_eq!(
		mode(&workspace.join("loop")) & 0o777,
		0o700,
		"only its owner enters the run-state directory"
	);

	// A rewrite keeps the file private.
	always_in(&file, "web_fetch").expect("the grant is kept");
	assert_eq!(
		mode(&file) & 0o777,
		0o600,
		"the rewrite leaves the mode alone"
	);

	reset_rules();
	let _ = fs::remove_dir_all(&workspace);
}
