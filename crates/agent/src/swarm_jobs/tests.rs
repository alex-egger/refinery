use super::*;
use refinery_tools::workspace::with_interactive_session;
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
