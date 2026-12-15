use super::*;

#[test]
fn finish_subagent_publishes_terminal_transition_once() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let id = 1_910_002;
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.push(make_record(id, "active"));
	}
	let completed_before = completed_subagent_count();
	let failed_before = failed_subagent_count();
	let mut events = subscribe_subagent_events();

	finish_subagent(id, WorkerOutcome::Cancelled, 17, true);
	finish_subagent(
		id,
		WorkerOutcome::Completed("late result".into()),
		99,
		false,
	);
	finish_subagent(id, WorkerOutcome::Failed("late failure".into()), 123, false);

	let record = get_subagent_record(id).expect("record must exist");
	assert_eq!(record.status, "cancelled");
	assert_eq!(record.elapsed_ms, 17);
	assert_eq!(completed_subagent_count(), completed_before);
	assert_eq!(failed_subagent_count(), failed_before);

	let mut cancellations = 0;
	while let Ok(notification) = events.try_recv() {
		if let SubagentNotification::Cancelled {
			id: event_id,
			elapsed_ms,
			background,
		} = notification
			&& event_id == id
		{
			cancellations += 1;
			assert_eq!(elapsed_ms, 17);
			assert!(
				background,
				"background cancellations must carry wakeup context"
			);
		}
	}
	assert_eq!(
		cancellations, 1,
		"terminal notification must be emitted once"
	);
	drop_record(id);
}

#[test]
fn typed_failure_with_cancel_text_is_not_classified_as_cancellation() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let id = 1_910_003;
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.push(make_record(id, "active"));
	}
	let failed_before = failed_subagent_count();
	let mut events = subscribe_subagent_events();

	finish_subagent(
		id,
		WorkerOutcome::Failed("subagent was cancelled by a failed tool".into()),
		42,
		false,
	);

	let record = get_subagent_record(id).expect("record must exist");
	assert_eq!(record.status, "failed");
	assert_eq!(failed_subagent_count(), failed_before + 1);
	while let Ok(notification) = events.try_recv() {
		assert!(
			!matches!(notification, SubagentNotification::Cancelled { id: event_id, .. } if event_id == id),
			"failure text must never be classified as cancellation"
		);
	}
	drop_record(id);
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn shutdown_subagents_signals_and_drains_spawned_tasks() {
	// The shutdown cancels every handle in the map, the other tests' among them, so it waits
	// its turn.
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let id = 1_910_004;
	let (cancel_tx, cancel_rx) = watch::channel(false);
	let (steer_tx, _steer_rx) = mpsc::unbounded_channel();
	let finished = Arc::new(AtomicBool::new(false));
	let task_finished = Arc::clone(&finished);
	let handle = tokio::spawn(async move {
		let mut cancel_rx = cancel_rx;
		if cancel_rx.changed().await.is_ok() && *cancel_rx.borrow() {
			task_finished.store(true, Ordering::SeqCst);
		}
	});

	if let Ok(mut handles) = SUBAGENT_HANDLES.write() {
		handles.push((
			id,
			SubagentControlHandle {
				cancel_tx,
				steer_tx,
			},
		));
	}
	track_background_task(id, handle);

	let shutdown = shutdown_subagents(std::time::Duration::from_millis(500)).await;
	assert!(shutdown.signalled >= 1);
	assert!(shutdown.drained >= 1);
	assert!(
		finished.load(Ordering::SeqCst),
		"shutdown must signal and await the retained worker"
	);

	if let Ok(mut handles) = SUBAGENT_HANDLES.write() {
		handles.retain(|(handle_id, _)| *handle_id != id);
	}
	if let Ok(mut tasks) = SUBAGENT_TASKS.write() {
		tasks.retain(|(task_id, _)| *task_id != id);
	}
}

#[test]
fn discarded_unspawned_launch_publishes_one_terminal_failure_and_releases_slot() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let queued_before = queued_subagent_count();
	let failed_before = failed_subagent_count();
	let mut events = subscribe_subagent_events();
	let mut launch = prepare_subagent(
		SubagentSpec {
			prompt: "discard before spawn".to_string(),
			role: Some("research".to_string()),
			model: Some("glm".to_string()),
			..SubagentSpec::default()
		},
		true,
	)
	.unwrap();
	let id = launch.task_id;
	// Simulate a prepared isolated worker: its branch/worktree must survive the discard.
	launch.prepared.task_worktree = Some(TaskWorktree {
		slug: "discard-task".to_string(),
		branch: "loop/task-discard".to_string(),
		worktree_git_root: PathBuf::from("/tmp/loop-worktrees/discard"),
		worktree_crate_root: PathBuf::from("/tmp/loop-worktrees/discard/crate"),
		base_commit: "deadbeef".to_string(),
	});
	assert!(get_subagent_record(id).is_some());
	assert_eq!(queued_subagent_count(), queued_before + 1);

	let note = discard_unspawned_subagent(launch, "stale claim");
	assert!(note.contains("stale claim"), "{note}");
	assert!(note.contains("loop/task-discard"), "{note}");
	assert!(note.contains("/tmp/loop-worktrees/discard/crate"), "{note}");
	assert!(
		get_subagent_record(id).is_none(),
		"unspawned worker record must be removed"
	);
	assert_eq!(queued_subagent_count(), queued_before);
	assert_eq!(failed_subagent_count(), failed_before + 1);
	assert!(
		!SUBAGENT_HANDLES
			.read()
			.expect("handles lock")
			.iter()
			.any(|(handle_id, _)| *handle_id == id),
		"control handle must be released"
	);

	let mut terminal = None;
	while let Ok(event) = events.try_recv() {
		if let SubagentNotification::Failed {
			id: failed_id,
			error,
			background,
			..
		} = event
			&& failed_id == id
		{
			terminal = Some((error, background));
		}
	}
	let (error, background) = terminal.expect("terminal failure notification");
	assert!(background, "background launch must stay background");
	assert!(error.contains("stale claim"), "{error}");

	// The record is gone, so a late runner/finish callback cannot double count or re-notify.
	finish_subagent(id, WorkerOutcome::Failed("late callback".into()), 0, true);
	assert_eq!(failed_subagent_count(), failed_before + 1);
}
