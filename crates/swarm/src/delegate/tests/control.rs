use super::*;

#[tokio::test]
async fn subagent_cancellation_mechanism_signals_active_workers() {
	// It asserts that nothing has signalled its handle yet, so it takes the lock the tests
	// that cancel every handle hold.
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let (cancel_tx, mut cancel_rx) = watch::channel(false);
	let (steer_tx, _steer_rx) = mpsc::unbounded_channel();
	let test_id = 9999;
	if let Ok(mut map) = SUBAGENT_HANDLES.write() {
		map.push((
			test_id,
			SubagentControlHandle {
				cancel_tx,
				steer_tx,
			},
		));
	}

	assert!(!*cancel_rx.borrow());
	let cancelled = cancel_subagent(test_id);
	assert!(cancelled);
	assert!(*cancel_rx.borrow_and_update());

	if let Ok(mut map) = SUBAGENT_HANDLES.write() {
		map.retain(|(id, _)| *id != test_id);
	}
}

#[tokio::test]
async fn subagent_steering_mechanism_transmits_directive() {
	let (cancel_tx, _cancel_rx) = watch::channel(false);
	let (steer_tx, mut steer_rx) = mpsc::unbounded_channel();
	let test_id = 8888;
	if let Ok(mut map) = SUBAGENT_HANDLES.write() {
		map.push((
			test_id,
			SubagentControlHandle {
				cancel_tx,
				steer_tx,
			},
		));
	}

	let res = steer_subagent(test_id, "check src/tui.rs");
	assert!(res.is_ok());
	assert_eq!(steer_rx.recv().await.as_deref(), Some("check src/tui.rs"));

	if let Ok(mut map) = SUBAGENT_HANDLES.write() {
		map.retain(|(id, _)| *id != test_id);
	}
}

#[tokio::test]
async fn subagent_notification_broadcasts_events() {
	let mut sub = subscribe_subagent_events();
	let target_id = 910_100;
	let _ = SUBAGENT_EVENT_TX.send(SubagentNotification::Queued { id: target_id });

	let found = tokio::time::timeout(std::time::Duration::from_secs(1), async {
		loop {
			if let Ok(SubagentNotification::Queued { id }) = sub.recv().await
				&& id == target_id
			{
				break;
			}
		}
	})
	.await;
	assert!(found.is_ok(), "expected matching Queued notification");
}

#[test]
fn steer_on_finished_or_unknown_subagent_fails_gracefully() {
	assert!(steer_subagent(999999, "do something").is_err());
}

#[tokio::test]
async fn cancel_all_subagents_signals_all_handles() {
	// It cancels every handle in the map, the other tests' among them, so it waits its turn.
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let (tx1, mut rx1) = watch::channel(false);
	let (tx2, mut rx2) = watch::channel(false);
	let (stx1, _srx1) = mpsc::unbounded_channel();
	let (stx2, _srx2) = mpsc::unbounded_channel();
	let id1 = 7771;
	let id2 = 7772;
	if let Ok(mut map) = SUBAGENT_HANDLES.write() {
		map.push((
			id1,
			SubagentControlHandle {
				cancel_tx: tx1,
				steer_tx: stx1,
			},
		));
		map.push((
			id2,
			SubagentControlHandle {
				cancel_tx: tx2,
				steer_tx: stx2,
			},
		));
	}

	let cancelled_count = cancel_all_subagents();
	assert!(cancelled_count >= 2);
	assert!(*rx1.borrow_and_update());
	assert!(*rx2.borrow_and_update());

	if let Ok(mut map) = SUBAGENT_HANDLES.write() {
		map.retain(|(id, _)| *id != id1 && *id != id2);
	}
}

#[test]
fn cancel_signal_is_idempotent_without_terminal_side_effects() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let id = 1_910_001;
	let (cancel_tx, mut cancel_rx) = watch::channel(false);
	let (steer_tx, _steer_rx) = mpsc::unbounded_channel();
	if let Ok(mut handles) = SUBAGENT_HANDLES.write() {
		handles.push((
			id,
			SubagentControlHandle {
				cancel_tx,
				steer_tx,
			},
		));
	}
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		// Non-visual status: the TUI live-preview test scans global records for
		// running/queued entries, so fixtures must not occupy those states.
		records.push(make_record(id, "waiting"));
	}
	QUEUED_SUBAGENTS.fetch_add(1, Ordering::SeqCst);
	let queued_before = queued_subagent_count();
	let mut events = subscribe_subagent_events();

	assert!(cancel_subagent(id));
	assert!(cancel_subagent(id));
	assert!(cancel_all_subagents() >= 1);
	assert!(*cancel_rx.borrow_and_update());

	assert_eq!(queued_subagent_count(), queued_before);
	assert_eq!(
		get_subagent_record(id).map(|record| record.status),
		Some("waiting".to_string()),
		"control signals must leave record transitions to the runner"
	);
	while let Ok(notification) = events.try_recv() {
		assert!(
			!matches!(notification, SubagentNotification::Cancelled { id: event_id, .. } if event_id == id),
			"cancel control must not emit terminal notifications"
		);
	}

	if let Ok(mut handles) = SUBAGENT_HANDLES.write() {
		handles.retain(|(handle_id, _)| *handle_id != id);
	}
	drop_record(id);
	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
}
