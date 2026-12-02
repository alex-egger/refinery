//! Background job registry and lifecycle for deferred swarm operations.

use std::{
	future::Future,
	sync::{
		Mutex, RwLock,
		atomic::{AtomicU64, AtomicUsize, Ordering},
	},
	time::Duration,
};

use serde_json::Value;
use tokio::{sync::mpsc, task::JoinHandle, time};

use crate::loop_v1::{
	budget::active_budget, session::SessionScope,
	swarm::orchestrate::execute_swarm_action_json,
	tools::workspace::current_interactive_session,
};

/// Result of an out-of-band swarm action, delivered to the main TUI event loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SwarmJobResult {
	Completed { title: String, output: String },
	Failed { title: String, error: String },
}

/// A job result tagged with the session that spawned it, so a closed session's late result can
/// never be rendered into a later session.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SwarmJobMessage {
	pub(super) session: u64,
	/// Interactive session that originated the deferred job, captured at spawn.
	pub(super) interactive_session: Option<u64>,
	pub(super) delta_tokens: u64,
	pub(super) delta_cost: f64,

	pub(super) result: SwarmJobResult,
}

struct JobSink {
	session: u64,
	tx: mpsc::UnboundedSender<SwarmJobMessage>,
}

static JOB_SINK: Mutex<Option<JobSink>> = Mutex::new(None);
static NEXT_JOB_SESSION: AtomicU64 = AtomicU64::new(1);

/// Tracked job handle paired with the interactive session that spawned it.
struct TrackedSwarmJob {
	interactive_session: Option<u64>,
	handle: JoinHandle<()>,
}

static JOB_HANDLES: RwLock<Vec<TrackedSwarmJob>> = RwLock::new(Vec::new());

/// Outcome of a bounded swarm job shutdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SwarmJobShutdown {
	pub total: usize,
	pub drained: usize,
}

/// Install the sink owned by the interactive session's main event loop.
///
/// Returns the session token stamped onto every job spawned while this sink is installed.
pub(super) fn set_job_sink(tx: mpsc::UnboundedSender<SwarmJobMessage>) -> u64 {
	let session = NEXT_JOB_SESSION.fetch_add(1, Ordering::Relaxed);
	*JOB_SINK
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner) = Some(JobSink { session, tx });
	session
}

pub(super) fn job_sink() -> Option<(u64, mpsc::UnboundedSender<SwarmJobMessage>)> {
	JOB_SINK
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner)
		.as_ref()
		.map(|sink| (sink.session, sink.tx.clone()))
}

/// Detach the current event-loop sink and invalidate its session token.
pub(super) fn clear_job_sink() {
	*JOB_SINK
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner) = None;
	NEXT_JOB_SESSION.fetch_add(1, Ordering::Relaxed);
}

/// Drop handles whose jobs have already finished so completed work cannot accumulate.
pub(super) fn prune_job_handles() {
	if let Ok(mut handles) = JOB_HANDLES.write() {
		handles.retain(|job| !job.handle.is_finished());
	}
}

/// Whether an interactive session still has a live deferred swarm job.
///
/// Finished handles are pruned first, so a completed job cannot keep a closed session alive.
pub(super) fn session_has_live_swarm_jobs(session: u64) -> bool {
	prune_job_handles();
	JOB_HANDLES
		.read()
		.map(|handles| {
			handles.iter().any(|job| {
				job.interactive_session == Some(session) && !job.handle.is_finished()
			})
		})
		.unwrap_or(false)
}

pub(super) fn track_job_handle(handle: JoinHandle<()>, interactive_session: Option<u64>) {
	prune_job_handles();
	if handle.is_finished() {
		return;
	}
	if let Ok(mut handles) = JOB_HANDLES.write() {
		handles.push(TrackedSwarmJob {
			interactive_session,
			handle,
		});
	}
}

#[cfg(test)]
pub(super) fn tracked_job_count() -> usize {
	JOB_HANDLES.read().map(|handles| handles.len()).unwrap_or(0)
}

/// Owns the payload and result sink only — no TUI handle crosses into the spawned task.
pub(super) async fn swarm_job_future<F>(
	title: String,
	job: F,
	session: u64,
	interactive_session: Option<u64>,
	tx: mpsc::UnboundedSender<SwarmJobMessage>,
) where
	F: Future<Output = std::result::Result<String, String>> + Send + 'static,
{
	let budget = active_budget();
	let tokens_before = budget.session_tokens();
	let cost_before = budget.session_cost_usd();
	let outcome = job.await;
	let delta_tokens = budget.session_tokens().saturating_sub(tokens_before);
	let delta_cost = (budget.session_cost_usd() - cost_before).max(0.0);
	let result = match outcome {
		Ok(output) => SwarmJobResult::Completed { title, output },
		Err(error) => SwarmJobResult::Failed { title, error },
	};
	let _ = tx.send(SwarmJobMessage {
		session,
		interactive_session,
		delta_tokens,
		delta_cost,
		result,
	});
}

pub(super) fn spawn_swarm_job(
	title: String,
	payload: Value,
	session: u64,
	tx: mpsc::UnboundedSender<SwarmJobMessage>,
) {
	let interactive_session = current_interactive_session();
	let session_scope = SessionScope::capture();
	let run = swarm_job_future(
		title,
		execute_swarm_action_json(payload),
		session,
		interactive_session,
		tx,
	);
	let handle = crate::loop_v1::session::spawn_with_session_scope(session_scope, run);
	track_job_handle(handle, interactive_session);
}

/// Clear the session sink and await outstanding jobs up to `timeout`, aborting stragglers.
pub(super) async fn shutdown_swarm_jobs(timeout: Duration) -> SwarmJobShutdown {
	clear_job_sink();
	let handles: Vec<JoinHandle<()>> = {
		let Ok(mut slots) = JOB_HANDLES.write() else {
			return SwarmJobShutdown {
				total: 0,
				drained: 0,
			};
		};
		std::mem::take(&mut *slots)
			.into_iter()
			.map(|job| job.handle)
			.filter(|handle| !handle.is_finished())
			.collect()
	};
	let total = handles.len();
	// Keep abort handles so a timed-out drain can stop work that would otherwise be detached.
	let aborts: Vec<_> = handles.iter().map(JoinHandle::abort_handle).collect();
	let drained = AtomicUsize::new(0);
	let drain = async {
		for handle in handles {
			let _ = handle.await;
			drained.fetch_add(1, Ordering::SeqCst);
		}
	};
	if time::timeout(timeout, drain).await.is_err() {
		for abort in aborts {
			abort.abort();
		}
	}
	SwarmJobShutdown {
		total,
		drained: drained.load(Ordering::SeqCst),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::workspace::with_interactive_session;
	use serde_json::json;

	static JOB_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

	struct JobTestGuard {
		_guard: std::sync::MutexGuard<'static, ()>,
	}

	fn reset_job_fixture() {
		let mut handles = JOB_HANDLES
			.write()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		for job in std::mem::take(&mut *handles) {
			job.handle.abort();
		}
		drop(handles);
		clear_job_sink();
		NEXT_JOB_SESSION.store(1, Ordering::Relaxed);
	}

	impl Drop for JobTestGuard {
		fn drop(&mut self) {
			reset_job_fixture();
		}
	}

	fn job_test_guard() -> JobTestGuard {
		let _guard = JOB_TEST_LOCK
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		reset_job_fixture();
		JobTestGuard { _guard }
	}

	#[tokio::test]
	async fn spawned_job_broadcasts_completion_and_failure() {
		let (tx, mut rx) = mpsc::unbounded_channel();
		tokio::spawn(swarm_job_future(
			"refinery convoy-1".to_string(),
			async { Ok("merged 1 branch".to_string()) },
			7,
			Some(17),
			tx.clone(),
		));
		let message = rx.recv().await.expect("completed job message");
		assert_eq!(message.session, 7);
		assert_eq!(message.interactive_session, Some(17));
		assert!(message.delta_cost >= 0.0);
		assert_eq!(
			message.result,
			SwarmJobResult::Completed {
				title: "refinery convoy-1".to_string(),
				output: "merged 1 branch".to_string(),
			}
		);
		tokio::spawn(swarm_job_future(
			"convoy convoy-2".to_string(),
			async { Err("dispatch failed".to_string()) },
			7,
			Some(17),
			tx.clone(),
		));
		let message = rx.recv().await.expect("failed job message");
		assert_eq!(message.session, 7);
		assert_eq!(message.interactive_session, Some(17));
		assert!(message.delta_cost >= 0.0);
		assert_eq!(
			message.result,
			SwarmJobResult::Failed {
				title: "convoy convoy-2".to_string(),
				error: "dispatch failed".to_string(),
			}
		);
	}

	#[test]
	fn swarm_job_future_is_send_and_owned() {
		fn require_send_static<T: Send + 'static>(_: T) {}
		let (tx, _rx) = mpsc::unbounded_channel();
		require_send_static(swarm_job_future(
			"refinery".to_string(),
			async { Ok(String::new()) },
			1,
			None,
			tx,
		));
	}

	#[tokio::test]
	async fn shutdown_swarm_jobs_clears_sink_and_drains_handles() {
		let _guard = job_test_guard();
		let (tx, mut rx) = mpsc::unbounded_channel();
		let session = set_job_sink(tx);
		let (current_session, sink) = job_sink().expect("installed sink");
		assert_eq!(current_session, session);
		tokio::spawn(swarm_job_future(
			"old session job".to_string(),
			async { Ok("late result".to_string()) },
			session,
			Some(session),
			sink,
		));
		let message = rx.recv().await.expect("job result delivered");
		assert_eq!(
			message.interactive_session,
			Some(session),
			"results carry their originating interactive session"
		);

		assert_eq!(
			message.session, session,
			"results carry their spawn session"
		);

		let finished_handle = tokio::spawn(async {});
		while !finished_handle.is_finished() {
			tokio::task::yield_now().await;
		}
		track_job_handle(finished_handle, None);

		assert_eq!(
			tracked_job_count(),
			0,
			"tracking must not retain already finished jobs"
		);

		let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
		let job_finished = std::sync::Arc::clone(&finished);
		let handle = tokio::spawn(async move {
			tokio::task::yield_now().await;
			job_finished.store(true, std::sync::atomic::Ordering::SeqCst);
		});
		track_job_handle(handle, None);

		assert_eq!(tracked_job_count(), 1);

		let shutdown = shutdown_swarm_jobs(Duration::from_secs(1)).await;
		assert_eq!(shutdown.total, 1);
		assert_eq!(shutdown.drained, 1);
		assert!(
			finished.load(std::sync::atomic::Ordering::SeqCst),
			"shutdown must await the tracked job"
		);
		assert!(
			job_sink().is_none(),
			"session exit must clear the global sink"
		);
		assert_eq!(tracked_job_count(), 0, "drained handles must be removed");
	}

	#[tokio::test]
	async fn deferred_job_captures_origin_at_spawn_and_carries_it_in_result() {
		let _guard = job_test_guard();
		NEXT_JOB_SESSION.store(7, Ordering::Relaxed);
		let (tx, mut rx) = mpsc::unbounded_channel();
		with_interactive_session(95, async {
			spawn_swarm_job(
				"swarm health".to_string(),
				json!({"action": "health"}),
				7,
				tx,
			);
		})
		.await;

		let message = time::timeout(Duration::from_secs(2), rx.recv())
			.await
			.expect("job result")
			.expect("message");
		assert_eq!(message.session, 7, "generation token is unchanged");
		assert_eq!(message.interactive_session, Some(95));
		assert!(matches!(message.result, SwarmJobResult::Completed { .. }));
	}

	#[tokio::test]
	async fn session_has_live_swarm_jobs_filters_origin_and_prunes_finished() {
		let _guard = job_test_guard();
		let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
		let live = tokio::spawn(async move {
			let _ = release_rx.await;
		});
		track_job_handle(live, Some(101));
		assert!(session_has_live_swarm_jobs(101));
		assert!(!session_has_live_swarm_jobs(102));

		release_tx.send(()).expect("release job");
		time::timeout(Duration::from_secs(2), async {
			while session_has_live_swarm_jobs(101) {
				time::sleep(Duration::from_millis(5)).await;
			}
		})
		.await
		.expect("finished job must be pruned");
		assert!(!session_has_live_swarm_jobs(101));
	}
}
