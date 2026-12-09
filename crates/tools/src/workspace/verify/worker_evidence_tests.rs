use super::*;

#[test]
fn worker_evidence_separates_missing_filtered_failed_and_unmutated() {
	let tracker = VerificationTracker::new();
	assert_eq!(
		tracker.worker_evidence().state,
		WorkerVerificationState::NotRequired
	);

	tracker.record_mutation("src/lib.rs");
	assert_eq!(
		tracker.worker_evidence().state,
		WorkerVerificationState::Missing
	);
	tracker.record_check_for_gen(true, 1);
	tracker.record_test_for_gen(true, true, 1);
	assert_eq!(
		tracker.worker_evidence().state,
		WorkerVerificationState::TargetedOnly
	);
	tracker.record_test_for_gen(false, false, 1);
	assert_eq!(
		tracker.worker_evidence().state,
		WorkerVerificationState::Failed
	);
}

#[test]
fn worker_evidence_requires_current_full_revision_and_detects_staleness() {
	let Some(revision) = source_revision_at(&workspace_root()) else {
		return;
	};
	let tracker = VerificationTracker::new();
	tracker.record_mutation("src/lib.rs");
	tracker.record_check_for_gen(true, 1);
	tracker.record_test_for_gen(true, false, 1);
	assert!(tracker.record_full_verify_for_gen(1, Some(revision)));
	let passed = tracker.worker_evidence();
	assert_eq!(passed.state, WorkerVerificationState::Passed);
	assert!(passed.full_unfiltered);
	assert!(passed.source_revision.is_some());

	tracker.record_mutation("src/lib.rs");
	assert_eq!(
		tracker.worker_evidence().state,
		WorkerVerificationState::Stale
	);
}
