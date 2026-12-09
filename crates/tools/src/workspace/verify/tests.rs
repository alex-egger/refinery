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
fn stale_generation_refuses_source_revision_stamp() {
	let tracker = VerificationTracker::new();
	tracker.record_mutation("src/lib.rs");
	let revision = refinery_base::build_info::SourceRevision::new("fnv1a64:test", 1);
	assert!(!tracker.record_full_verify_for_gen(0, Some(revision)));
	assert!(tracker.verified_source_revision().is_none());
}
