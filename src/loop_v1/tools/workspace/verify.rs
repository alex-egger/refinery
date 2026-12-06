//! Typed verification state machine: the `VerificationTracker` recording check/test evidence.

use std::{collections::BTreeSet, path::Path, sync::Mutex};

use crate::loop_v1::build_info::{SourceRevision, source_revision_at};

#[cfg(test)]
#[cfg(test)]
use super::workspace_root;

// ── Typed Verification State Machine ─────────────────────────────────────────
/// Path-free evidence captured from the task-local verification tracker.
#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
pub(crate) struct WorkerVerificationEvidence {
	pub mutations: bool,
	pub state: WorkerVerificationState,
	pub full_unfiltered: bool,
	pub source_revision: Option<String>,
}

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WorkerVerificationState {
	#[default]
	Missing,
	NotRequired,
	Passed,
	Failed,
	Stale,
	TargetedOnly,
}

#[derive(Debug, Default)]
struct VerifyInner {
	dirty_files: BTreeSet<String>,
	check_passed: bool,
	test_passed: bool,
	mutation_gen: u64,
	/// Source actually covered by the latest accepted FULL cargo_verify, if fingerprintable.
	verified_source_revision: Option<SourceRevision>,
	last_failed: bool,
	last_test_filtered: bool,
	stale_after_verify: bool,
	full_verify_recorded: bool,
}

/// Thread-safe tracker ensuring code mutations are validated with `cargo_check` and `cargo_test`.
#[derive(Debug, Default)]
pub(crate) struct VerificationTracker {
	inner: Mutex<VerifyInner>,
}

impl VerificationTracker {
	pub fn new() -> Self {
		Self::default()
	}

	/// Record a mutation to `rel_path`. If it affects Rust compilation/tests, marks the
	/// workspace unverified and returns a short reminder footer for tool output.
	pub fn record_mutation(&self, rel_path: &str) -> Option<String> {
		if !is_verifiable_build_file(rel_path) {
			return None;
		}
		let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		guard.dirty_files.insert(rel_path.to_string());
		guard.stale_after_verify |= guard.verified_source_revision.is_some();
		guard.check_passed = false;
		guard.test_passed = false;
		guard.verified_source_revision = None;
		guard.last_failed = false;
		guard.last_test_filtered = false;
		guard.mutation_gen = guard.mutation_gen.wrapping_add(1);
		let count = guard.dirty_files.len();
		let noun = if count == 1 { "file" } else { "files" };
		Some(format!(
			"[verify: {count} build {noun} pending — run `cargo_verify`]"
		))
	}

	/// Current monotonic mutation generation counter.
	pub fn current_generation(&self) -> u64 {
		let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		guard.mutation_gen
	}

	/// Record the outcome of `cargo_check` / `cargo clippy` gated against `start_gen`.
	/// If another worker mutated build files while `cargo check` was running, `dirty_files`
	/// remains unverified.
	pub fn record_check_for_gen(&self, ok: bool, start_gen: u64) {
		let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		if !ok {
			guard.check_passed = false;
			guard.last_failed = true;
			return;
		}
		if guard.mutation_gen != start_gen {
			return;
		}
		guard.check_passed = true;
		if guard.test_passed {
			guard.dirty_files.clear();
		}
	}

	/// Record the outcome of `cargo_check` / `cargo clippy`.
	#[cfg(test)]
	pub fn record_check(&self, ok: bool) {
		let gen_now = self.current_generation();
		self.record_check_for_gen(ok, gen_now);
	}

	/// Record the outcome of `cargo_test` gated against `start_gen`.
	///
	/// Filtered test runs only validate a targeted subset and therefore never satisfy full
	/// verification or clear `dirty_files`.
	pub fn record_test_for_gen(&self, ok: bool, filtered: bool, start_gen: u64) {
		let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		if !ok {
			guard.test_passed = false;
			guard.last_failed = true;
			guard.last_test_filtered = false;
			return;
		}
		if guard.mutation_gen != start_gen {
			return;
		}
		if filtered {
			guard.last_test_filtered = true;
			guard.last_failed = false;
			return;
		}
		guard.test_passed = true;
		guard.check_passed = true;
		guard.dirty_files.clear();
	}

	/// Atomically restore full check + test state and optionally stamp the exact source covered
	/// by a successful FULL cargo_verify. `None` means the source fingerprint was unavailable;
	/// it preserves legacy tracker behavior without acquiring a verified-current claim.
	/// Returns `false` if a concurrent tracked mutation advanced `mutation_gen`.
	pub fn record_full_verify_for_gen(
		&self,
		expected_gen: u64,
		source_revision: Option<SourceRevision>,
	) -> bool {
		let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		if guard.mutation_gen != expected_gen {
			return false;
		}
		guard.check_passed = true;
		guard.test_passed = true;
		guard.dirty_files.clear();
		guard.verified_source_revision = source_revision;
		guard.full_verify_recorded = true;
		guard.stale_after_verify = false;
		guard.last_failed = false;
		guard.last_test_filtered = false;
		true
	}

	/// Restore legacy full check + test state without asserting source provenance.
	#[cfg(test)]
	pub fn restore_full_verify_for_gen(&self, expected_gen: u64) -> bool {
		self.record_full_verify_for_gen(expected_gen, None)
	}

	/// Exact source revision stamped by an accepted FULL cargo_verify, if any.
	pub fn verified_source_revision(&self) -> Option<SourceRevision> {
		let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		guard.verified_source_revision.clone()
	}

	/// Record the outcome of `cargo_test`.
	#[cfg(test)]
	pub fn record_test(&self, ok: bool, filtered: bool) {
		let gen_now = self.current_generation();
		self.record_test_for_gen(ok, filtered, gen_now);
	}

	/// Reset dirty tracking when workspace state is reverted to a clean checkpoint.
	pub fn clear_after_restore(&self) {
		let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		guard.dirty_files.clear();
		guard.check_passed = true;
		guard.test_passed = true;
		guard.verified_source_revision = None;
		guard.last_failed = false;
		guard.last_test_filtered = false;
		guard.stale_after_verify = false;
		guard.full_verify_recorded = false;
		guard.mutation_gen = guard.mutation_gen.wrapping_add(1);
	}

	pub fn needs_verification(&self) -> bool {
		let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		!guard.dirty_files.is_empty()
	}

	/// Count of currently unverified build-relevant files.
	pub fn unverified_count(&self) -> usize {
		let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		guard.dirty_files.len()
	}

	/// Capture only the evidence the worker lifecycle may use for a terminal decision.
	#[cfg(test)]
	pub fn worker_evidence(&self) -> WorkerVerificationEvidence {
		self.worker_evidence_at(&workspace_root())
	}

	pub fn worker_evidence_at(&self, root: &Path) -> WorkerVerificationEvidence {
		let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		let mutations = guard.mutation_gen > 0;
		let revision = guard.verified_source_revision.clone();
		let current = source_revision_at(root);
		let revision_current = revision.is_some() && revision == current;
		let revision_stale = revision.is_some() && current.is_some() && revision != current;
		let full_unfiltered = guard.full_verify_recorded
			&& guard.check_passed
			&& guard.test_passed
			&& guard.dirty_files.is_empty()
			&& revision_current;
		let state = if !mutations {
			WorkerVerificationState::NotRequired
		} else if guard.last_failed {
			WorkerVerificationState::Failed
		} else if guard.stale_after_verify || revision_stale {
			WorkerVerificationState::Stale
		} else if full_unfiltered {
			WorkerVerificationState::Passed
		} else if guard.last_test_filtered || guard.check_passed || guard.test_passed {
			WorkerVerificationState::TargetedOnly
		} else {
			WorkerVerificationState::Missing
		};
		WorkerVerificationEvidence {
			mutations,
			state,
			full_unfiltered,
			source_revision: revision.map(|r| r.fingerprint),
		}
	}

	/// Snapshot of unverified build-relevant file paths and current check/test flags.
	pub fn pending_summary(&self) -> Option<(Vec<String>, bool, bool)> {
		let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		if guard.dirty_files.is_empty() {
			None
		} else {
			Some((
				guard.dirty_files.iter().cloned().collect(),
				guard.check_passed,
				guard.test_passed,
			))
		}
	}
}

fn is_verifiable_build_file(rel_path: &str) -> bool {
	rel_path.ends_with(".rs")
		|| rel_path.ends_with("Cargo.toml")
		|| rel_path.ends_with("Cargo.lock")
		|| rel_path == "src/system.md"
		|| rel_path == "src/mayor_system.md"
}

#[cfg(test)]
mod tests {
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
		let revision = crate::loop_v1::build_info::SourceRevision::new("fnv1a64:test", 1);
		assert!(!tracker.record_full_verify_for_gen(0, Some(revision)));
		assert!(tracker.verified_source_revision().is_none());
	}
}

#[cfg(test)]
mod worker_evidence_tests {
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
}
