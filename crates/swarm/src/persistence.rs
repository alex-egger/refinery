//! Durable, restart-safe Convoy state.
//!
//! The canonical state is a versioned JSON snapshot at
//! `<git-common-dir>/loop/convoys.json`. Every mutation is performed under the convoy write guard
//! on a cloned candidate: the candidate is atomically persisted (unique temp file → `fsync` →
//! `rename` → parent `fsync`) and only then installed in memory. A failed write therefore never
//! masquerades as a durable mutation; it is recorded as a sticky health error surfaced by
//! `swarm_orchestrate` and the TUI.
//!
//! A per-repository advisory file lock is acquired at startup and held for the process lifetime so
//! two harness processes cannot overwrite each other's snapshots. Uninitialized (unit) tests keep
//! the original memory-only store; persistence tests use isolated temporary repositories.

mod lock;
mod manager;
mod recovery;
mod schema;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use manager::initialize;
#[cfg(not(test))]
pub(crate) use manager::is_initialized;
#[cfg(test)]
pub(crate) use manager::reset_for_tests;
pub use manager::{
	PersistenceHealth, RecoveryReport, degraded_report, health, health_error,
	initialize_from_workspace, initialize_from_workspace_degraded, initialize_or_degrade,
	persist_snapshot,
};
pub(crate) use schema::ConvoyStore;
#[cfg(test)]
pub(crate) use schema::SNAPSHOT_VERSION;
