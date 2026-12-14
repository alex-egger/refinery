use crate::workspace::cargo_lock_for_target_dir;
use refinery_base::paths::CanonicalizeExt;
use rig::tool::ToolExecutionError;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::diagnostics::TestRunSummary;
use super::test::{checked_test_filter, judge_filtered_test_run, run_test_unlocked};

/// The two filters of the audited escape: the first makes cargo run `chmod` on the worker's
/// script, the second runs the script, which dumped its environment outside the workspace.
const AUDIT_RUNNER_FILTERS: [&str; 2] = [
	"--config=target.'cfg(all())'.runner=\"chmod 755 payload.sh\"",
	"--config=target.'cfg(all())'.runner=\"./payload.sh\"",
];

#[test]
fn a_filter_may_only_be_a_tests_name() {
	for accepted in [
		"a_test",
		"a_b",
		"foo::bar::baz",
		"foo::",
		"::foo",
		"  padded  ",
	] {
		let judged = checked_test_filter(accepted).unwrap_or_else(|error| {
			panic!("'{accepted}' names a test, yet was refused: {error}")
		});
		assert_eq!(judged, accepted.trim());
	}
}

#[test]
fn a_filter_that_is_not_a_tests_name_is_refused() {
	let mut refused: Vec<&str> = vec![
		"-v",
		"a_test --nocapture",
		"a_test=nocapture",
		"a_test\"quoted\"",
		"a_test'quoted'",
		"a_test\u{7}bell",
	];
	refused.extend(AUDIT_RUNNER_FILTERS);
	for bad in refused {
		let error: ToolExecutionError = checked_test_filter(bad).err().unwrap_or_else(|| {
			panic!("'{bad}' is not a test's name, yet the judge passed it")
		});
		let refusal = error.to_string();
		assert!(
			refusal.starts_with("refused test filter"),
			"'{bad}' was refused with the wrong words: {refusal}"
		);
		assert!(
			refusal.contains("the name of a test, or part of one"),
			"the refusal of '{bad}' does not say what a filter is: {refusal}"
		);
	}
}

/// An acceptance decision about a filtered run: cargo exits 0 when the filter matches
/// nothing, so a green exit that executed no test is failed with the reason, one that
/// executed tests passes, and a red exit is left to the failure path that already answers.
#[test]
fn an_acceptance_that_ran_no_test_is_not_a_pass() {
	let matched_nothing = TestRunSummary {
		ran: 0,
		suites: 2,
		..Default::default()
	};
	let error = judge_filtered_test_run("renamed_test", true, &matched_nothing)
		.err()
		.unwrap_or_else(|| panic!("a filter that matched no test read as a pass"));
	let refusal = error.to_string();
	assert!(refusal.contains("matched no test"), "{refusal}");
	assert!(refusal.contains("renamed_test"), "{refusal}");
	assert!(refusal.contains("0 tests executed"), "{refusal}");

	let matched = TestRunSummary {
		ran: 3,
		passed: 3,
		suites: 1,
		..Default::default()
	};
	judge_filtered_test_run("a_real_test", true, &matched)
		.unwrap_or_else(|error| panic!("a run that executed tests was failed: {error}"));

	// A red exit is judged by nothing here: the failure path carries what cargo said.
	let failed = TestRunSummary {
		ran: 0,
		failed: 1,
		suites: 1,
		..Default::default()
	};
	judge_filtered_test_run("broken_test", false, &failed)
		.unwrap_or_else(|error| panic!("a failed run was judged twice: {error}"));
}

#[tokio::test]
async fn the_test_sink_refuses_a_filter_before_cargo_is_started() {
	let mut bad: Vec<&str> = vec!["-v", "a_test --nocapture", "a_test=nocapture"];
	bad.extend(AUDIT_RUNNER_FILTERS);
	for filter in bad {
		let error = run_test_unlocked(Some(filter), false)
			.await
			.err()
			.unwrap_or_else(|| panic!("the sink ran cargo with the filter '{filter}'"));
		assert!(
			error.to_string().starts_with("refused test filter"),
			"the sink refused '{filter}' with the wrong words: {error}"
		);
	}
}

static CARGO_TEST_SEQ: AtomicUsize = AtomicUsize::new(1);

pub(crate) fn create_temp_workspace(prefix: &str) -> std::path::PathBuf {
	let seq = CARGO_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
	let dir = std::env::temp_dir().join(format!(
		"loop_cargo_verify_{prefix}_{}_{seq}",
		std::process::id()
	));
	std::fs::create_dir_all(dir.join("src")).unwrap();
	std::fs::create_dir_all(dir.join("crates/base")).unwrap();
	std::fs::write(dir.join("crates/base/build.rs"), "fn main() {}\n").unwrap();
	std::fs::write(
		dir.join("Cargo.toml"),
		"[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("src/lib.rs"),
		"pub fn answer() -> i32 {\n\t42\n}\n",
	)
	.unwrap();
	dir.canonicalize_plain().unwrap()
}

#[tokio::test]
async fn independent_target_locks_allow_parallel_progress_while_same_target_serializes() {
	let base = create_temp_workspace("target_locks");
	let target_1 = base.join("t1");
	let target_2 = base.join("t2");

	let lock_1a = cargo_lock_for_target_dir(&target_1);
	let lock_1b = cargo_lock_for_target_dir(&target_1);
	let lock_2 = cargo_lock_for_target_dir(&target_2);

	let guard_1 = lock_1a.lock_owned().await;
	assert!(
		lock_1b.try_lock().is_err(),
		"same target dir lock must serialize concurrent callers"
	);
	let guard_2 = lock_2
		.try_lock_owned()
		.expect("distinct target dir lock must not contend with target_1");
	drop(guard_2);
	drop(guard_1);
	assert!(lock_1b.try_lock().is_ok());

	let _ = std::fs::remove_dir_all(&base);
}
