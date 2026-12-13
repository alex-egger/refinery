use std::sync::{
	Barrier, LazyLock,
	atomic::{AtomicBool, AtomicUsize, Ordering},
};

/// Simulate a concurrent requeue between worker preparation and ID binding.
pub(super) static STALE_AFTER_PREPARE: AtomicBool = AtomicBool::new(false);
/// Simulate another worker binding itself after preparation but before this launch's bind.
pub(super) static BOUND_AFTER_PREPARE: AtomicBool = AtomicBool::new(false);
/// Pause an automatic dispatch immediately before its atomic running-check/claim section.
pub(super) static PARK_BEFORE_AUTOMATIC_CLAIM: AtomicBool = AtomicBool::new(false);
pub(super) static AUTOMATIC_CLAIM_PARKED: LazyLock<Barrier> =
	LazyLock::new(|| Barrier::new(2));
pub(super) static AUTOMATIC_CLAIM_RELEASE: LazyLock<Barrier> =
	LazyLock::new(|| Barrier::new(2));
pub(super) static PREPARED_ID: AtomicUsize = AtomicUsize::new(0);
pub(super) static SPAWN_CALLS_AT_BIND: AtomicUsize = AtomicUsize::new(0);
pub(super) static DRIVE_STARTS_AT_BIND: AtomicUsize = AtomicUsize::new(0);

pub(super) fn reset() {
	BOUND_AFTER_PREPARE.store(false, Ordering::SeqCst);
	PARK_BEFORE_AUTOMATIC_CLAIM.store(false, Ordering::SeqCst);
	STALE_AFTER_PREPARE.store(false, Ordering::SeqCst);
	PREPARED_ID.store(0, Ordering::SeqCst);
	SPAWN_CALLS_AT_BIND.store(0, Ordering::SeqCst);
	DRIVE_STARTS_AT_BIND.store(0, Ordering::SeqCst);
}
