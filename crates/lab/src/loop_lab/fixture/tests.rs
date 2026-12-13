use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

static NEXT: AtomicUsize = AtomicUsize::new(1);

fn root() -> PathBuf {
	let root = std::env::temp_dir().join(format!(
		"loop-lab-fixture-test-{}-{}",
		std::process::id(),
		NEXT.fetch_add(1, Ordering::Relaxed)
	));
	let _ = fs::remove_dir_all(&root);
	fs::create_dir_all(&root).unwrap();
	root
}

fn write(root: &Path, path: &str, content: &str) {
	let target = root.join(path);
	fs::create_dir_all(target.parent().unwrap()).unwrap();
	fs::write(target, content).unwrap();
}

#[test]
fn deterministic_base_and_independent_scope_include_untracked_and_deleted() {
	let suite = root();
	write(
		&suite,
		"fixtures/tiny/src/lib.rs",
		"pub fn value() -> u8 { 0 }\n",
	);
	write(&suite, "fixtures/tiny/delete.txt", "base\n");
	let first = suite.join("out/first");
	let second = suite.join("out/second");
	let prepared = prepare_fixture(&suite, "fixtures/tiny", &first).unwrap();
	let other = prepare_fixture(&suite, "fixtures/tiny", &second).unwrap();
	assert_eq!(prepared.digest, other.digest);
	assert_eq!(prepared.base_commit, other.base_commit);

	fs::remove_file(first.join("delete.txt")).unwrap();
	write(&first, "src/lib.rs", "pub fn value() -> u8 { 1 }\n");
	write(&first, "untracked.txt", "off scope\n");
	let observed = observe_fixture(&first, &prepared, &["src/lib.rs".to_string()]);
	assert_eq!(observed.changed_files.len(), 3);
	assert_eq!(
		observed.off_scope_files,
		vec!["delete.txt", "untracked.txt"]
	);
	assert!(!observed.scope_passed);
	assert!(observed.patch.contains("+pub fn value() -> u8 { 1 }"));
	assert!(observed.patch.contains("-base"));

	let _ = fs::remove_dir_all(suite);
}

#[test]
fn a_prepared_fixture_is_its_own_workspace_root() {
	let suite = root();
	write(
		&suite,
		"fixtures/tiny/Cargo.toml",
		"[package]\nname = \"tiny\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
	);
	write(
		&suite,
		"fixtures/tiny/src/lib.rs",
		"pub fn value() -> u8 { 0 }\n",
	);
	// The parent a run has when its output directory sits inside a repository.
	write(&suite, "Cargo.toml", "[workspace]\nmembers = []\n");

	let first = suite.join("out/first/repo");
	let prepared = prepare_fixture(&suite, "fixtures/tiny", &first).unwrap();
	let manifest = fs::read_to_string(first.join("Cargo.toml")).unwrap();
	assert!(manifest.starts_with("[package]"));
	assert!(manifest.contains("[workspace]"));

	// The digest covers the prepared fixture, so two runs of one suite still agree.
	let second = suite.join("out/second/repo");
	let other = prepare_fixture(&suite, "fixtures/tiny", &second).unwrap();
	assert_eq!(prepared.digest, other.digest);

	let _ = fs::remove_dir_all(suite);
}

#[test]
fn a_prepared_fixture_lock_is_settled_before_the_baseline() {
	let suite = root();
	write(
		&suite,
		"fixtures/tiny/Cargo.toml",
		"[package]\nname = \"tiny\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
	);
	write(
		&suite,
		"fixtures/tiny/Cargo.lock",
		"version = 4\n\n[[package]]\nname = \"tiny\"\nversion = \"0.1.0\"\n",
	);
	write(
		&suite,
		"fixtures/tiny/src/lib.rs",
		"pub fn value() -> u8 { 0 }\n",
	);

	let destination = suite.join("out/trial/repo");
	prepare_fixture(&suite, "fixtures/tiny", &destination).unwrap();
	let lock = fs::read_to_string(destination.join("Cargo.lock")).unwrap();
	assert!(
		lock.contains("@generated"),
		"a prepared fixture's lock is in cargo's own form"
	);

	// The agent's verification runs cargo without `--locked`; that must change nothing, or a
	// correct patch is judged a scope violation for a file the agent never touched.
	let before = fs::read(destination.join("Cargo.lock")).unwrap();
	let status = std::process::Command::new("cargo")
		.args(["metadata", "--offline", "--format-version", "1"])
		.current_dir(&destination)
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.status()
		.unwrap();
	assert!(status.success());
	assert_eq!(
		before,
		fs::read(destination.join("Cargo.lock")).unwrap(),
		"an unlocked cargo run must leave a prepared fixture alone"
	);

	let _ = fs::remove_dir_all(suite);
}

#[test]
fn a_fixture_that_declares_a_workspace_is_left_alone() {
	let suite = root();
	write(
		&suite,
		"fixtures/tiny/Cargo.toml",
		"[workspace]\nmembers = []\n\n[package]\nname = \"tiny\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
	);
	write(
		&suite,
		"fixtures/tiny/src/lib.rs",
		"pub fn value() -> u8 { 0 }\n",
	);

	let destination = suite.join("out/trial/repo");
	prepare_fixture(&suite, "fixtures/tiny", &destination).unwrap();
	let manifest = fs::read_to_string(destination.join("Cargo.toml")).unwrap();
	assert_eq!(manifest.matches("[workspace]").count(), 1);

	let _ = fs::remove_dir_all(suite);
}
