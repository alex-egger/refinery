use super::*;

#[test]
fn escalation_resolution_preserves_requeue_and_free_text() {
	let payload = escalations_payload("resolve 7 --requeue Retry only src/lib.rs").unwrap();
	assert_eq!(payload["escalation_id"], 7);
	assert_eq!(payload["requeue"], true);
	assert_eq!(payload["resolution"], "Retry only src/lib.rs");
	assert!(escalations_payload("resolve nope hello").is_err());
}

#[test]
fn parses_mode_and_convoy_json_without_beads() {
	assert_eq!(
		swarm_payload("mode mayor").unwrap(),
		json!({"action": "config", "mode": "mayor"})
	);
	let payload = convoy_payload(r#"new {"title":"T","goal":"G","tasks":[]}"#).unwrap();
	assert_eq!(payload["action"], "create");
	assert_eq!(payload["title"], "T");
}

#[test]
fn classifies_dispatch_refinery_and_scheduler_catch_up_as_deferred() {
	assert_eq!(
		classify_swarm_work(
			"convoy",
			json!({"action": "dispatch", "convoy_id": "convoy-1"})
		),
		SwarmWork::Deferred {
			title: "convoy convoy-1".to_string(),
			payload: json!({"action": "dispatch", "convoy_id": "convoy-1"}),
		}
	);
	assert!(matches!(
		classify_swarm_work(
			"refinery",
			json!({"action": "refinery", "convoy_id": "convoy-2", "prune": false})
		),
		SwarmWork::Deferred { .. }
	));
	for payload in [
		json!({"action": "create", "dispatch": true}),
		json!({"action": "formula", "formula": "swift"}),
		json!({"action": "show", "convoy_id": "convoy-1"}),
		json!({"action": "config", "mode": "mayor"}),
		json!({"action": "escalations"}),
		json!({"action": "prune"}),
	] {
		assert!(matches!(
			classify_swarm_work("convoy", payload.clone()),
			SwarmWork::Inline(ref inline) if inline == &payload
		));
	}
}

#[test]
fn parses_scheduler_status_and_controls() {
	assert_eq!(
		swarm_payload("scheduler").unwrap(),
		json!({"action": "scheduler", "scheduler_action": "status"})
	);
	assert_eq!(
		swarm_payload("scheduler convoy-7").unwrap(),
		json!({
			"action": "scheduler", "scheduler_action": "status", "convoy_id": "convoy-7"
		})
	);
	for operation in ["pause", "resume", "start"] {
		assert_eq!(
			swarm_payload(&format!("{operation} convoy-7")).unwrap(),
			json!({
				"action": "scheduler", "scheduler_action": operation, "convoy_id": "convoy-7"
			})
		);
		assert!(swarm_payload(operation).is_err());
		assert!(swarm_payload(&format!("{operation} convoy-7 extra")).is_err());
	}
	assert!(swarm_payload("scheduler one two").is_err());
	// The pre-existing status command remains the config action.
	assert_eq!(
		swarm_payload("status").unwrap(),
		json!({"action": "config"})
	);
}

#[test]
fn scheduler_resume_and_start_are_deferred_but_status_and_pause_are_inline() {
	for operation in ["resume", "start"] {
		let payload = json!({
			"action": "scheduler", "scheduler_action": operation, "convoy_id": "convoy-9"
		});
		assert_eq!(
			classify_swarm_work("swarm", payload.clone()),
			SwarmWork::Deferred {
				title: "swarm convoy-9".to_string(),
				payload,
			}
		);
	}
	for payload in [
		json!({"action": "scheduler", "scheduler_action": "status"}),
		json!({
			"action": "scheduler", "scheduler_action": "pause", "convoy_id": "convoy-9"
		}),
	] {
		assert!(matches!(
			classify_swarm_work("swarm", payload.clone()),
			SwarmWork::Inline(inline) if inline == payload
		));
	}
}
