use super::*;

#[test]
fn witness_nudges_then_aborts_on_identical_tool_loops() {
	let mut w = WitnessState::default();
	assert_eq!(
		w.observe_tool_outcome("read_file", r#"{"file":"a.rs"}"#, false),
		WitnessVerdict::Healthy
	);
	assert_eq!(
		w.observe_tool_outcome("read_file", r#"{"file":"a.rs"}"#, false),
		WitnessVerdict::Healthy
	);
	assert!(matches!(
		w.observe_tool_outcome("read_file", r#"{"file":"a.rs"}"#, false),
		WitnessVerdict::Nudge(_)
	));
	assert_eq!(
		w.observe_tool_outcome("read_file", r#"{"file":"a.rs"}"#, false),
		WitnessVerdict::Healthy
	);
	assert!(matches!(
		w.observe_tool_outcome("read_file", r#"{"file":"a.rs"}"#, false),
		WitnessVerdict::Abort(_)
	));
}

#[test]
fn witness_tracks_and_resets_consecutive_error_streaks() {
	let mut w = WitnessState::default();
	for idx in 0..3 {
		assert_eq!(
			w.observe_tool_outcome("patch_lines", &format!("{idx}"), true),
			WitnessVerdict::Healthy
		);
	}
	assert!(matches!(
		w.observe_tool_outcome("patch_lines", "3", true),
		WitnessVerdict::Nudge(_)
	));
	// A single clean call resets the streak.
	assert_eq!(
		w.observe_tool_outcome("read_file", "clean", false),
		WitnessVerdict::Healthy
	);
	assert_eq!(w.consecutive_errors, 0);
}

fn assert_counts_as_loop_call(tool_name: &str, raw_args: &str) {
	let mut w = WitnessState::default();
	for call in 1..=LOOP_ABORT_THRESHOLD {
		let verdict = w.observe_tool_outcome(tool_name, raw_args, false);
		if call == LOOP_WARN_THRESHOLD {
			assert!(
				matches!(verdict, WitnessVerdict::Nudge(_)),
				"expected loop nudge for {tool_name} {raw_args}, got {verdict:?}"
			);
		} else if call == LOOP_ABORT_THRESHOLD {
			assert!(
				matches!(verdict, WitnessVerdict::Abort(_)),
				"expected loop abort for {tool_name} {raw_args}, got {verdict:?}"
			);
		} else {
			assert_eq!(verdict, WitnessVerdict::Healthy);
		}
	}
	assert_eq!(w.recent_calls.len(), LOOP_ABORT_THRESHOLD);
}

#[test]
fn witness_exempts_delegate_task_status_list_and_result_polls() {
	let mut w = WitnessState::default();
	let polls = [
		r#"{"action":"status"}"#,
		r#"{"action":"list","limit":50}"#,
		r#"{"action":"result","task_id":7}"#,
	];
	for _ in 0..(RECENT_CALL_WINDOW * 4) {
		for poll in polls {
			assert_eq!(
				w.observe_tool_outcome("delegate_task", poll, false),
				WitnessVerdict::Healthy
			);
		}
	}
	assert!(w.recent_calls.is_empty());
	assert!(!w.loop_warned);
}

#[test]
fn witness_exempts_swarm_and_scheduler_status_polls() {
	let mut w = WitnessState::default();
	let polls = [
		r#"{"action":"LIST"}"#,
		r#"{"action":" list "}"#,
		r#"{"action":"ShOw","convoy_id":3}"#,
		r#"{"action":" SHOW\n"}"#,
		r#"{"action":"scheduler"}"#,
		r#"{"action":" SCHEDULER ","scheduler_action":"STATUS"}"#,
		r#"{"action":"scheduler","scheduler_action":" status \n","convoy_id":"c"}"#,
	];
	for _ in 0..(RECENT_CALL_WINDOW * 4) {
		for poll in polls {
			assert_eq!(
				w.observe_tool_outcome("swarm_orchestrate", poll, false),
				WitnessVerdict::Healthy
			);
		}
	}
	assert!(w.recent_calls.is_empty());
	assert!(!w.loop_warned);
}

#[test]
fn witness_still_counts_spawn_create_and_dispatch_calls() {
	assert_counts_as_loop_call("delegate_task", r#"{"action":"run","task":"x"}"#);
	assert_counts_as_loop_call("delegate_task", r#"{"action":"delegate","task":"x"}"#);
	// delegate_task polls are exact-lowercase only: no case folding or trimming.
	assert_counts_as_loop_call("delegate_task", r#"{"action":"STATUS"}"#);
	assert_counts_as_loop_call("delegate_task", r#"{"action":"list "}"#);
	assert_counts_as_loop_call(
		"swarm_orchestrate",
		r#"{"action":"create","title":"T","goal":"G"}"#,
	);
	assert_counts_as_loop_call(
		"swarm_orchestrate",
		r#"{"action":"dispatch","convoy_id":1}"#,
	);
	assert_counts_as_loop_call(
		"swarm_orchestrate",
		r#"{"action":"formula","formula":"recon-plan-execute"}"#,
	);
	for operation in ["pause", "resume", "start"] {
		assert_counts_as_loop_call(
			"swarm_orchestrate",
			&format!(
				r#"{{"action":"scheduler","scheduler_action":"{operation}","convoy_id":"c"}}"#
			),
		);
	}
	assert_counts_as_loop_call(
		"swarm_orchestrate",
		r#"{"action":"scheduler","scheduler_action":"unknown"}"#,
	);
	assert_counts_as_loop_call(
		"swarm_orchestrate",
		r#"{"action":"scheduler","scheduler_action":7}"#,
	);
}

#[test]
fn witness_malformed_or_non_string_args_are_not_exempt() {
	for raw_args in [
		"not json",
		"",
		r#"{"action":"list""#,
		r#"{"action":7}"#,
		r#"{"action":null}"#,
		r#"{"action":["list"]}"#,
		r#"{"other":"status"}"#,
		r#"{"nested":{"action":"status"}}"#,
	] {
		assert_counts_as_loop_call("delegate_task", raw_args);
		assert_counts_as_loop_call("swarm_orchestrate", raw_args);
	}
}

#[test]
fn witness_polls_do_not_dilute_interleaved_non_poll_loops() {
	let mut w = WitnessState::default();
	let edit = r#"{"file":"a.rs"}"#;
	for _ in 0..(LOOP_WARN_THRESHOLD - 1) {
		assert_eq!(
			w.observe_tool_outcome("read_file", edit, false),
			WitnessVerdict::Healthy
		);
		assert_eq!(
			w.observe_tool_outcome("delegate_task", r#"{"action":"status"}"#, false),
			WitnessVerdict::Healthy
		);
	}
	assert!(matches!(
		w.observe_tool_outcome("read_file", edit, false),
		WitnessVerdict::Nudge(_)
	));

	// A burst of polls must not evict the earlier read_file calls from the window.
	for _ in 0..(RECENT_CALL_WINDOW * 2) {
		assert_eq!(
			w.observe_tool_outcome("swarm_orchestrate", r#"{"action":"LIST"}"#, false),
			WitnessVerdict::Healthy
		);
	}
	assert_eq!(w.recent_calls.len(), LOOP_WARN_THRESHOLD);
	assert_eq!(
		w.observe_tool_outcome("read_file", edit, false),
		WitnessVerdict::Healthy
	);
	assert!(matches!(
		w.observe_tool_outcome("read_file", edit, false),
		WitnessVerdict::Abort(_)
	));
}

#[test]
fn witness_polling_errors_still_drive_the_error_streak() {
	let mut w = WitnessState::default();
	for idx in 0..(ERROR_STREAK_WARN - 1) {
		let args = format!(r#"{{"action":"result","task_id":{idx}}}"#);
		assert_eq!(
			w.observe_tool_outcome("delegate_task", &args, true),
			WitnessVerdict::Healthy
		);
	}
	assert!(matches!(
		w.observe_tool_outcome("delegate_task", r#"{"action":"result","task_id":3}"#, true),
		WitnessVerdict::Nudge(_)
	));
	assert_eq!(w.consecutive_errors, ERROR_STREAK_WARN);
	assert!(w.recent_calls.is_empty());

	// A successful poll resets the streak exactly like any other clean tool call.
	assert_eq!(
		w.observe_tool_outcome("swarm_orchestrate", r#"{"action":" LIST "}"#, false),
		WitnessVerdict::Healthy
	);
	assert_eq!(w.consecutive_errors, 0);
	assert!(!w.error_warned);

	for idx in 0..ERROR_STREAK_ABORT {
		let args = format!(r#"{{"action":"show","convoy_id":{idx}}}"#);
		let verdict = w.observe_tool_outcome("swarm_orchestrate", &args, true);
		if idx + 1 == ERROR_STREAK_WARN {
			assert!(matches!(verdict, WitnessVerdict::Nudge(_)));
		} else if idx + 1 == ERROR_STREAK_ABORT {
			assert!(matches!(verdict, WitnessVerdict::Abort(_)));
		} else {
			assert_eq!(verdict, WitnessVerdict::Healthy);
		}
	}
	assert_eq!(w.consecutive_errors, ERROR_STREAK_ABORT);
	assert!(w.recent_calls.is_empty());
}
