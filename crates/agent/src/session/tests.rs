use super::*;

#[test]
fn persistent_sessions_keep_independent_history_queues_and_drafts() {
	let mut main = SessionState::new(MAIN_SESSION_ID, "main", Verbosity::Compact);
	let mut other = SessionState::new(2, "research", main.verbosity);
	main.messages.push(Message::user("main history"));
	main.queued_prompts.push_back("main queued".to_string());
	other.composer.insert_paste("other draft");

	assert_eq!(other.verbosity, Verbosity::Compact);
	assert!(other.messages.is_empty());
	assert!(other.queued_prompts.is_empty());
	assert!(main.composer.is_empty());
	assert_eq!(other.title, "research");
	assert!(!Arc::ptr_eq(&main.scope.budget, &other.scope.budget));
	assert!(!Arc::ptr_eq(
		&main.scope.workspace.as_ref().unwrap().verify,
		&other.scope.workspace.as_ref().unwrap().verify
	));
}

#[test]
fn usage_and_model_switch_queues_remain_session_local() {
	let mut main = SessionState::new(MAIN_SESSION_ID, "main", Verbosity::Compact);
	let mut other = SessionState::new(2, "research", Verbosity::Compact);
	main.record_usage(100, 0.25);
	other.record_usage(40, 0.10);
	assert_eq!(main.session_tokens, 100);
	assert_eq!(other.session_tokens, 40);
	assert_eq!(main.session_cost, 0.25);
	assert_eq!(other.session_cost, 0.10);

	assert!(
		main.prompt_or_queue_for_model_switch("after switch".to_string(), true)
			.is_none()
	);
	assert_eq!(
		main.queued_prompts.back().map(String::as_str),
		Some("after switch")
	);
	assert_eq!(
		other
			.prompt_or_queue_for_model_switch("start now".to_string(), false)
			.as_deref(),
		Some("start now")
	);
	assert!(other.queued_prompts.is_empty());
}

#[test]
fn close_parsing_never_turns_an_invalid_id_into_close_active() {
	assert_eq!(tab_close_target("/tabclose", 7).unwrap().unwrap(), 7);
	assert_eq!(tab_close_target("/tab close 3", 7).unwrap().unwrap(), 3);
	assert!(tab_close_target("/tabclose nope", 7).unwrap().is_err());
	assert!(tab_close_target("/tab close nope", 7).unwrap().is_err());
	assert!(tab_close_target("/tabnext", 7).is_none());
	assert!(is_tab_list_command("/tabs"));
	assert!(is_tab_list_command("/tab list"));
	assert!(is_tab_new_command("/tab new research"));
	assert!(is_tab_jump_command("/tabjump"));
	assert!(is_tab_jump_command("/tab wait"));
	assert!(!is_tab_jump_command("/tabnext"));
}

#[test]
fn close_guard_reports_work_that_would_be_lost() {
	let mut state = SessionState::new(2, "research", Verbosity::Verbose);
	state.queued_prompts.push_back("queued".to_string());
	state.composer.insert_paste("draft");
	state.pending_bg_wakeups.push(9);
	let reason = state.close_block_reason(false, true, 2, 1, true).unwrap();
	for expected in [
		"turn is still running",
		"1 prompt(s) are queued",
		"non-empty draft",
		"2 active and 1 queued",
		"waiting to be synthesized",
		"swarm job is still running",
	] {
		assert!(
			reason.contains(expected),
			"missing {expected:?} in {reason:?}"
		);
	}
	assert!(
		SessionState::new(1, "main", Verbosity::Verbose)
			.close_block_reason(true, false, 0, 0, false)
			.unwrap()
			.contains("last tab")
	);
}

#[test]
fn legacy_background_origin_is_main_without_rewriting_explicit_origins() {
	assert_eq!(origin_session_id(None), MAIN_SESSION_ID);
	assert_eq!(origin_session_id(Some(1)), MAIN_SESSION_ID);
	assert_eq!(origin_session_id(Some(42)), 42);
}
