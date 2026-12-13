use super::*;

#[test]
fn a_subagent_is_named_by_its_role_when_its_record_holds_one() {
	assert_eq!(label(7, Some("research")), "#7 (research)");
	assert_eq!(label(7, Some("")), "#7");
	assert_eq!(label(7, None), "#7");
}

#[test]
fn closed_stream_sweeps_at_cadence_while_active_or_queued() {
	let start = Instant::now();
	let mut tracker = ClosedStreamResync::started(start);

	assert!(!tracker.poll_resync(start + CLOSED_STREAM_RESYNC_CADENCE / 2, 1, 0));
	assert!(tracker.poll_resync(start + CLOSED_STREAM_RESYNC_CADENCE, 1, 0));
	assert!(!tracker.poll_resync(
		start + CLOSED_STREAM_RESYNC_CADENCE + Duration::from_millis(1),
		1,
		0
	));
	assert!(tracker.poll_resync(start + 2 * CLOSED_STREAM_RESYNC_CADENCE, 0, 1));
}

#[test]
fn closed_stream_stops_after_one_final_sweep_once_pool_drains() {
	let start = Instant::now();
	let mut tracker = ClosedStreamResync::started(start);
	let busy = start + CLOSED_STREAM_RESYNC_CADENCE;
	let idle = busy + CLOSED_STREAM_RESYNC_CADENCE;

	assert!(tracker.poll_resync(busy, 1, 0));
	assert!(tracker.poll_resync(idle, 0, 2));

	// The counters can drop before the terminal record is written, so the first idle
	// observation only arms the final sweep.
	let drained = idle + CLOSED_STREAM_RESYNC_CADENCE;
	assert!(!tracker.poll_resync(drained, 0, 0));
	let final_sweep = drained + CLOSED_STREAM_RESYNC_CADENCE;
	assert!(tracker.poll_resync(final_sweep, 0, 0));
	for missed in 1..5 {
		assert!(!tracker.poll_resync(
			final_sweep + missed * CLOSED_STREAM_RESYNC_CADENCE,
			0,
			0
		));
	}
}

#[test]
fn closed_stream_rearms_when_new_workers_arrive_after_draining() {
	let start = Instant::now();
	let mut tracker = ClosedStreamResync::started(start);
	let drained = start + CLOSED_STREAM_RESYNC_CADENCE;
	assert!(!tracker.poll_resync(drained, 0, 0));
	let final_sweep = drained + CLOSED_STREAM_RESYNC_CADENCE;
	assert!(tracker.poll_resync(final_sweep, 0, 0));

	let rearmed = final_sweep + CLOSED_STREAM_RESYNC_CADENCE;
	assert!(tracker.poll_resync(rearmed, 0, 1));
	assert!(!tracker.poll_resync(rearmed + CLOSED_STREAM_RESYNC_CADENCE, 0, 0));
}

#[test]
fn wakeup_promotion_uses_only_the_origin_sessions_counts() {
	let mut busy_pending = vec![11];
	let mut busy_queue = VecDeque::new();
	let mut busy_announced = HashSet::new();
	promote_background_wakeups_with_counts(
		0,
		1,
		&mut busy_pending,
		&mut busy_queue,
		&mut busy_announced,
	);
	assert_eq!(busy_pending, vec![11]);
	assert!(busy_queue.is_empty());
	assert!(busy_announced.is_empty());

	let mut idle_pending = vec![21, 22];
	let mut idle_queue = VecDeque::new();
	let mut idle_announced = HashSet::new();
	promote_background_wakeups_with_counts(
		0,
		0,
		&mut idle_pending,
		&mut idle_queue,
		&mut idle_announced,
	);
	assert!(idle_pending.is_empty());
	assert_eq!(idle_queue.len(), 1);
	assert!(idle_queue[0].contains("#21, #22"));
	assert_eq!(idle_announced, HashSet::from([21, 22]));
}
