//! Bounded draining of spawned background subagent tasks during agent shutdown.

use std::sync::RwLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::task::JoinHandle;

use super::control::cancel_all_subagents;

/// Spawned background workers, retained so shutdown can await them instead of detaching them.
pub(super) static SUBAGENT_TASKS: RwLock<Vec<(usize, JoinHandle<()>)>> =
	RwLock::new(Vec::new());

/// Outcome of a bounded subagent shutdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubagentShutdown {
	/// Number of live workers that received a cancellation signal.
	pub signalled: usize,
	/// Number of spawned workers that finished before the deadline.
	pub drained: usize,
}

pub(super) fn track_background_task(task_id: usize, handle: JoinHandle<()>) {
	if let Ok(mut tasks) = SUBAGENT_TASKS.write() {
		tasks.retain(|(_, existing)| !existing.is_finished());
		tasks.push((task_id, handle));
	}
}

fn take_background_tasks() -> Vec<JoinHandle<()>> {
	let Ok(mut tasks) = SUBAGENT_TASKS.write() else {
		return Vec::new();
	};
	std::mem::take(&mut *tasks)
		.into_iter()
		.filter(|(_, handle)| !handle.is_finished())
		.map(|(_, handle)| handle)
		.collect()
}

/// Signal every live subagent and await their spawned tasks, bounded by `timeout`.
///
/// The runner still owns each terminal transition; this only coordinates task draining. Handles
/// that miss the deadline are detached so shutdown never blocks on an unresponsive worker.
pub fn shutdown_subagents(
	timeout: Duration,
) -> refinery_base::BoxedFuture<'static, SubagentShutdown> {
	std::boxed::Box::pin(shutdown_subagents_chain(timeout))
}

async fn shutdown_subagents_chain(timeout: Duration) -> SubagentShutdown {
	let signalled = cancel_all_subagents();
	let handles = take_background_tasks();
	let drained = AtomicUsize::new(0);
	let drain = async {
		for handle in handles {
			let _ = handle.await;
			drained.fetch_add(1, Ordering::SeqCst);
		}
	};
	let _ = tokio::time::timeout(timeout, drain).await;
	SubagentShutdown {
		signalled,
		drained: drained.load(Ordering::SeqCst),
	}
}
