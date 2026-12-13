use super::*;

#[test]
fn status_is_allowed_for_short_lived_read_only_control() {
	assert!(short_lived_action_allowed("status"));
	assert!(!short_lived_action_allowed("dispatch"));
	assert!(!short_lived_action_allowed("unknown"));
}

#[test]
fn offline_scheduler_status_reports_the_durable_pause_flag() {
	let native = json!({
		"action": "scheduler",
		"scheduler_action": "status",
		"scope": "process-local",
		"convoys": [{
			"convoy_id": "convoy-1",
			"state": "paused",
			"task_counts": {"total": 2, "pending": 1, "completed": 1}
		}]
	});
	let offline = offline_scheduler_status(native);
	assert_eq!(offline["scope"], "offline-durable");
	assert_eq!(offline["process_local_state_observed"], false);
	// The pause flag is durable, so a short-lived process reads the real state rather than
	// refusing to claim one it can see.
	assert_eq!(offline["convoys"][0]["state"], "paused");
	assert_eq!(offline["convoys"][0]["task_counts"]["total"], 2);
	assert!(
		offline["note"]
			.as_str()
			.unwrap()
			.contains("durable pause flag")
	);
}
