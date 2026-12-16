use super::*;
use crate::convoy::{ConvoyTaskSpec, claim_ready_wave, create_convoy, update_convoy_task};
use crate::delegate::COUNTER_TEST_LOCK;

/// A convoy with one running task of `role` that may touch `touch_paths`, and the assignment its
/// worker completes under.
fn running_task(role: &str, touch_paths: &[&str]) -> ConvoyAssignment {
	let convoy = create_convoy(
		"Scope at commit",
		"what a worker may touch",
		vec![ConvoyTaskSpec {
			id: "scoped".into(),
			title: "Scoped".into(),
			prompt: "do scoped work".into(),
			role: Some(role.into()),
			touch_paths: touch_paths.iter().map(|path| path.to_string()).collect(),
			..Default::default()
		}],
	)
	.expect("valid convoy");
	let wave = claim_ready_wave(&convoy.id).expect("claim");
	ConvoyAssignment {
		convoy_id: convoy.id,
		task_id: "scoped".into(),
		attempt: wave[0].1.attempt,
	}
}

fn named(paths: &[&str]) -> Vec<String> {
	paths.iter().map(|path| path.to_string()).collect()
}

/// What a worker's commit is judged on. A file its task named is no violation and one it did not
/// name is; a name covers a path and what lies under it, and not a longer name; a protected path
/// is a violation though the task names it; a task that names nothing may touch anything but
/// those; and with no assignment there is nothing to judge against. Creation refuses a mutating
/// task that names nothing and one that names a protected path, so those two states are made the
/// way stored state could hold them. Without this the check could be inverted, or emptied, and no
/// test would say.
#[test]
fn a_commit_is_judged_against_its_task_s_paths_and_the_protected_ones() {
	let _serial = COUNTER_TEST_LOCK
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	let assignment = running_task("polecat", &["src/lib.rs", "crates/base"]);
	assert!(
		scope_violations(
			Some(&assignment),
			&named(&["src/lib.rs", "crates/base/src/lib.rs"])
		)
		.is_empty(),
		"a named file, and a file under a named directory"
	);
	assert_eq!(
		scope_violations(
			Some(&assignment),
			&named(&[
				"src/lib.rs",
				"src/lib.rsx",
				"src/other.rs",
				"crates/baseline/notes.md"
			])
		),
		named(&["src/lib.rsx", "src/other.rs", "crates/baseline/notes.md"]),
		"a name is not a prefix of a longer one"
	);

	// Creation refuses a task that claims a protected path; the commit checks for one anyway, for
	// a task whose scope was widened after it was created, so that is how this task is made.
	let naming_the_gate = running_task("polecat", &["src/lib.rs"]);
	update_convoy_task(&naming_the_gate.convoy_id, "scoped", |task| {
		task.touch_paths = named(&["src/lib.rs", "justfile"]);
	})
	.expect("the task is in the convoy");
	assert_eq!(
		scope_violations(Some(&naming_the_gate), &named(&["justfile"])),
		named(&["justfile"]),
		"a protected path is a violation though the task names it"
	);

	let unscoped = running_task("research", &[]);
	assert!(
		scope_violations(Some(&unscoped), &named(&["src/other.rs", "docs/README.md"]))
			.is_empty(),
		"a task that names nothing may touch anything: the scout that edits no file"
	);
	assert_eq!(
		scope_violations(Some(&unscoped), &named(&["justfile"])),
		named(&["justfile"]),
		"but not a protected path"
	);

	assert!(
		scope_violations(None, &named(&["src/other.rs", "justfile"])).is_empty(),
		"with no assignment there is no task to check against"
	);
}
