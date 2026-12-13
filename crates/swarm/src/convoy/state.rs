//! Shared in-process store and ID/timestamp state for Convoys and escalations.
//!
//! Two stores exist: an uninitialized memory-only store (unit tests / embedders that never ran
//! `AgentLoop::from_env`) and a durable store installed by persistence initialization. All writes
//! to the durable store go through [`WriteGuard::mutate`], which clones the state, persists the
//! candidate, and only installs it in memory after a successful atomic write.

use std::{
	ops::Deref,
	sync::{LazyLock, RwLock, RwLockReadGuard, RwLockWriteGuard},
	time::{SystemTime, UNIX_EPOCH},
};

use crate::persistence::{self, ConvoyStore};

use super::types::{ConvoyTask, ConvoyUpdateRejected};
use refinery_base::Error;

#[derive(Default)]
struct StoreSlot {
	store: RwLock<ConvoyStore>,
}

static MEMORY_STORE: LazyLock<StoreSlot> = LazyLock::new(|| StoreSlot {
	store: RwLock::new(ConvoyStore::default()),
});
static DURABLE_STORE: LazyLock<StoreSlot> = LazyLock::new(|| StoreSlot {
	store: RwLock::new(ConvoyStore::default()),
});

pub(super) enum ReadGuard<'a> {
	Memory(RwLockReadGuard<'a, ConvoyStore>),
	Durable(RwLockReadGuard<'a, ConvoyStore>),
}

impl Deref for ReadGuard<'_> {
	type Target = ConvoyStore;

	fn deref(&self) -> &Self::Target {
		match self {
			Self::Memory(guard) => guard,
			Self::Durable(guard) => guard,
		}
	}
}

/// Write lock held for the entire clone → persist → install sequence.
///
/// `DerefMut` is intentionally not implemented: durable mutations must use [`Self::mutate`] so a
/// failed snapshot write can never leave an in-memory-only mutation behind unnoticed.
pub(super) struct WriteGuard<'a> {
	guard: RwLockWriteGuard<'a, ConvoyStore>,
	durable: bool,
}

impl Deref for WriteGuard<'_> {
	type Target = ConvoyStore;

	fn deref(&self) -> &Self::Target {
		&self.guard
	}
}

impl WriteGuard<'_> {
	pub(super) fn mutate<T>(
		&mut self,
		f: impl FnOnce(&mut ConvoyStore) -> T,
	) -> Result<T, Error> {
		if !self.durable {
			return Ok(f(&mut self.guard));
		}
		let mut candidate = self.guard.clone();
		let output = f(&mut candidate);
		persistence::persist_snapshot(&candidate)?;
		*self.guard = candidate;
		Ok(output)
	}
}

pub(crate) fn durable_active() -> bool {
	#[cfg(test)]
	{
		TEST_STORE_MODE.with(|mode| mode.get())
	}
	#[cfg(not(test))]
	{
		persistence::is_initialized()
	}
}

#[cfg(test)]
std::thread_local! {
	static TEST_STORE_MODE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Test-only switch: persistence tests opt in on their own thread so unrelated unit tests keep
/// using the memory-only store even while a temporary durable session is active elsewhere.
#[cfg(test)]
pub(crate) fn set_test_store_mode(durable: bool) {
	TEST_STORE_MODE.with(|mode| mode.set(durable));
}

/// Install the recovered snapshot as the durable store (called by persistence initialization).
pub(crate) fn install_durable_store(store: ConvoyStore) {
	let mut durable = DURABLE_STORE
		.store
		.write()
		.unwrap_or_else(|e| e.into_inner());
	*durable = store;
}

#[cfg(test)]
pub(crate) fn clear_durable_for_tests() {
	set_test_store_mode(true);
	let mut durable = DURABLE_STORE
		.store
		.write()
		.unwrap_or_else(|e| e.into_inner());
	*durable = ConvoyStore::default();
}

pub(super) fn unix_now() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|d| d.as_secs())
		.unwrap_or(0)
}

pub(super) fn next_convoy_id(store: &mut ConvoyStore) -> String {
	store.next_convoy_num = store.next_convoy_num.saturating_add(1);
	format!("convoy-{}", store.next_convoy_num.saturating_sub(1))
}

pub(super) fn next_escalation_id(store: &mut ConvoyStore) -> usize {
	store.next_escalation_id = store.next_escalation_id.saturating_add(1);
	usize::try_from(store.next_escalation_id.saturating_sub(1)).unwrap_or(usize::MAX)
}

pub(super) fn write_store<'a>() -> WriteGuard<'a> {
	let durable = durable_active();
	let slot = if durable {
		&DURABLE_STORE
	} else {
		&MEMORY_STORE
	};
	WriteGuard {
		guard: slot.store.write().unwrap_or_else(|e| e.into_inner()),
		durable,
	}
}

pub(super) fn read_store() -> ReadGuard<'static> {
	if durable_active() {
		ReadGuard::Durable(
			DURABLE_STORE
				.store
				.read()
				.unwrap_or_else(|e| e.into_inner()),
		)
	} else {
		ReadGuard::Memory(MEMORY_STORE.store.read().unwrap_or_else(|e| e.into_inner()))
	}
}

/// Resolve a task by convoy/task IDs and enforce the generation (and optional worker) fence.
///
/// Callers hold the store lock; no mutation happens unless every binding matches.
pub(super) fn fenced_task<'a>(
	store: &'a ConvoyStore,
	convoy_id: &str,
	task_id: &str,
	attempt: u64,
	subagent_id: Option<usize>,
) -> Result<&'a ConvoyTask, ConvoyUpdateRejected> {
	let task = store
		.convoys
		.iter()
		.find(|c| c.id == convoy_id)
		.and_then(|c| c.tasks.iter().find(|t| t.id == task_id))
		.ok_or(ConvoyUpdateRejected::MissingTask)?;
	check_fence(task, attempt, subagent_id)?;
	Ok(task)
}

/// Mutable counterpart of [`fenced_task`] used on a candidate store inside `mutate`.
pub(super) fn fenced_task_mut<'a>(
	store: &'a mut ConvoyStore,
	convoy_id: &str,
	task_id: &str,
	attempt: u64,
	subagent_id: Option<usize>,
) -> Result<&'a mut ConvoyTask, ConvoyUpdateRejected> {
	let task = store
		.convoys
		.iter_mut()
		.find(|c| c.id == convoy_id)
		.and_then(|c| c.tasks.iter_mut().find(|t| t.id == task_id))
		.ok_or(ConvoyUpdateRejected::MissingTask)?;
	check_fence(task, attempt, subagent_id)?;
	Ok(task)
}

fn check_fence(
	task: &ConvoyTask,
	attempt: u64,
	subagent_id: Option<usize>,
) -> Result<(), ConvoyUpdateRejected> {
	if task.attempt != attempt {
		return Err(ConvoyUpdateRejected::StaleAttempt {
			expected: attempt,
			actual: task.attempt,
		});
	}
	if let Some(expected) = subagent_id
		&& task.subagent_id != Some(expected)
	{
		return Err(ConvoyUpdateRejected::StaleSubagent {
			expected,
			actual: task.subagent_id,
		});
	}
	Ok(())
}
