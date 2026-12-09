use super::*;

#[test]
fn verification_tracker_requires_both_check_and_test_before_clearing() {
	let tracker = VerificationTracker::new();
	assert!(!tracker.needs_verification());

	assert!(tracker.record_mutation("README.md").is_none());
	assert!(!tracker.needs_verification());

	assert!(tracker.record_mutation("src/lib.rs").is_some());
	assert!(tracker.needs_verification());
	assert_eq!(tracker.unverified_count(), 1);

	tracker.record_check(true);
	assert!(tracker.needs_verification());

	// Filtered/targeted test runs must never satisfy full verification or clear dirty state.
	tracker.record_test(true, true);
	assert!(tracker.needs_verification());
	assert_eq!(tracker.unverified_count(), 1);

	// Full (unfiltered) test pass satisfies check + test and clears dirty state.
	tracker.record_test(true, false);
	assert!(!tracker.needs_verification());

	tracker.record_mutation("src/main.rs");
	assert!(tracker.needs_verification());
	let g = tracker.current_generation();
	assert!(!tracker.restore_full_verify_for_gen(g.wrapping_add(1)));
	assert!(tracker.needs_verification());
	assert!(tracker.restore_full_verify_for_gen(g));
	assert!(!tracker.needs_verification());
}

#[test]
fn verification_tracker_rejects_stale_generation_clear() {
	let tracker = VerificationTracker::new();
	tracker.record_mutation("src/a.rs");
	let gen_before = tracker.current_generation();

	// Simulate a concurrent worker mutating `src/b.rs` while check/test were in flight.
	tracker.record_mutation("src/b.rs");
	tracker.record_check_for_gen(true, gen_before);
	tracker.record_test_for_gen(true, false, gen_before);
	assert!(
		tracker.needs_verification(),
		"stale generation check/test must not clear concurrent mutations"
	);

	let gen_latest = tracker.current_generation();
	tracker.record_test_for_gen(true, false, gen_latest);
	assert!(!tracker.needs_verification());
}

#[test]
fn a_shell_command_leaves_the_workspace_unverified_until_a_full_run() {
	let tracker = VerificationTracker::new();
	assert!(!tracker.needs_verification());

	// A shell may write any file, so it dirties the workspace without naming one.
	assert!(tracker.record_untracked_mutation().is_some());
	assert!(tracker.needs_verification());
	assert_eq!(tracker.unverified_count(), 1);

	let generation = tracker.current_generation();
	tracker.record_check_for_gen(true, generation);
	tracker.record_test_for_gen(true, true, generation);
	assert!(
		tracker.needs_verification(),
		"a filtered run must not clear an unnamed mutation"
	);

	tracker.record_test_for_gen(true, false, generation);
	assert!(!tracker.needs_verification());
}

#[test]
fn a_restore_never_asserts_a_verification_that_never_happened() {
	let tracker = VerificationTracker::new();
	tracker.record_mutation("src/lib.rs");
	let generation = tracker.current_generation();
	tracker.record_check_for_gen(true, generation);
	tracker.record_test_for_gen(true, false, generation);
	assert!(!tracker.needs_verification());

	tracker.clear_after_restore();
	assert!(tracker.needs_verification());
	assert_eq!(tracker.unverified_count(), 1);
	assert!(tracker.verified_source_revision().is_none());
}

#[test]
fn every_shipped_prompt_counts_as_a_build_file() {
	let tracker = VerificationTracker::new();
	for prompt in [
		"src/system.md",
		"src/local_system.md",
		"src/mayor_system.md",
	] {
		assert!(
			tracker.record_mutation(prompt).is_some(),
			"{prompt} must dirty the workspace"
		);
	}
}

#[test]
fn stale_generation_refuses_source_revision_stamp() {
	let tracker = VerificationTracker::new();
	tracker.record_mutation("src/lib.rs");
	let revision = refinery_base::build_info::SourceRevision::new("fnv1a64:test", 1);
	assert!(!tracker.record_full_verify_for_gen(0, Some(revision)));
	assert!(tracker.verified_source_revision().is_none());
}
