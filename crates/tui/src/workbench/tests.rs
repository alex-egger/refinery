//! Tests for the workbench: approval key routing, tabs, the command palette, the tab picker,
//! and the tab summary.

use super::*;
use refinery_tools::{approval::ApprovalSubject, permissions::PermissionClass};

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
	KeyEvent::new(code, modifiers)
}

fn shell(session_id: SessionId, id: u64) -> ApprovalRequest {
	ApprovalRequest {
		id,
		session_id,
		since: Instant::now(),
		subject: ApprovalSubject::Shell {
			command: "cargo test".into(),
			cwd: ".".into(),
			timeout_secs: 60,
		},
	}
}

fn read(session_id: SessionId, id: u64) -> ApprovalRequest {
	ApprovalRequest {
		id,
		session_id,
		since: Instant::now(),
		subject: ApprovalSubject::Tool {
			name: "read_file".into(),
			class: PermissionClass::Read,
			summary: "file src/main.rs".into(),
		},
	}
}

fn ask(wb: &mut Workbench) {
	wb.push_approval(shell(wb.active_id(), 7));
}

/// These tests answer key after key with no pause between them, as a person at a screen
/// never would.
fn quick_answers(wb: &mut Workbench) {
	wb.answer_gap = Duration::ZERO;
}

#[test]
fn a_letter_of_a_typed_sentence_is_not_an_answer() {
	let mut wb = Workbench::new();
	wb.push_approval(read(wb.active_id(), 8));
	// The prompt came up mid-word: "Walk" has an `a` in it.
	for letter in "Walk".chars() {
		assert_eq!(
			wb.route_key(key(KeyCode::Char(letter), KeyModifiers::NONE)),
			KeyRoute::Consumed
		);
	}
	assert!(
		wb.active_approval().is_some(),
		"the `a` of the sentence allowed nothing"
	);
	// An answer right behind a `y` is one key too many as well.
	assert_eq!(
		wb.route_key(key(KeyCode::Char('y'), KeyModifiers::NONE)),
		KeyRoute::Consumed
	);
	assert!(wb.active_approval().is_some());
	// Once the typing has stopped, the same key is an answer.
	wb.last_key_at = Some(Instant::now() - 2 * ANSWER_GAP);
	assert!(matches!(
		wb.route_key(key(KeyCode::Char('a'), KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::Approval {
			request_id: 8,
			decision: ApprovalDecision::ApprovedAlways,
			..
		})
	));
}

#[test]
fn a_waiting_shell_command_takes_y_n_and_esc() {
	let mut wb = Workbench::new();
	quick_answers(&mut wb);
	let session = wb.active_id();
	ask(&mut wb);
	assert_eq!(
		wb.route_key(key(KeyCode::Char('y'), KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::Approval {
			session_id: session,
			request_id: 7,
			decision: ApprovalDecision::Approved
		})
	);
	assert!(wb.active_approval().is_none());

	ask(&mut wb);
	assert!(matches!(
		wb.route_key(key(KeyCode::Char('N'), KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::Approval {
			decision: ApprovalDecision::Denied,
			..
		})
	));
	ask(&mut wb);
	assert!(matches!(
		wb.route_key(key(KeyCode::Esc, KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::Approval {
			decision: ApprovalDecision::Denied,
			..
		})
	));
}

#[test]
fn a_waiting_tool_call_can_be_allowed_always_a_shell_command_cannot() {
	let mut wb = Workbench::new();
	quick_answers(&mut wb);
	wb.push_approval(read(wb.active_id(), 8));
	assert!(matches!(
		wb.route_key(key(KeyCode::Char('a'), KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::Approval {
			request_id: 8,
			decision: ApprovalDecision::ApprovedAlways,
			..
		})
	));

	// A held control key is not an answer, even for a tool.
	wb.push_approval(read(wb.active_id(), 9));
	assert_eq!(
		wb.route_key(key(KeyCode::Char('a'), KeyModifiers::CONTROL)),
		KeyRoute::Consumed
	);
	assert!(matches!(
		wb.route_key(key(KeyCode::Char('A'), KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::Approval {
			request_id: 9,
			decision: ApprovalDecision::ApprovedAlways,
			..
		})
	));

	// A shell command is arbitrary: `a` reaches nothing and the call keeps waiting.
	ask(&mut wb);
	assert_eq!(
		wb.route_key(key(KeyCode::Char('a'), KeyModifiers::NONE)),
		KeyRoute::Consumed
	);
	assert!(wb.active_approval().is_some());
}

#[test]
fn while_a_command_waits_nothing_reaches_the_composer_but_the_tabs_do() {
	let mut wb = Workbench::new();
	quick_answers(&mut wb);
	ask(&mut wb);
	for code in [
		KeyCode::Char('a'),
		KeyCode::Enter,
		KeyCode::Backspace,
		KeyCode::Up,
	] {
		assert_eq!(
			wb.route_key(key(code, KeyModifiers::NONE)),
			KeyRoute::Consumed
		);
	}
	assert!(wb.active_approval().is_some());
	// A held control key is not an answer.
	assert_eq!(
		wb.route_key(key(KeyCode::Char('y'), KeyModifiers::CONTROL)),
		KeyRoute::Consumed
	);
	assert!(matches!(
		wb.route_key(key(KeyCode::Char('t'), KeyModifiers::CONTROL)),
		KeyRoute::Action(WorkbenchAction::NewTab(None))
	));
	assert!(matches!(
		wb.route_key(key(KeyCode::BackTab, KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::PrevTab)
	));
	assert!(
		wb.active_approval().is_some(),
		"the tab keys are not an answer"
	);
}

#[test]
fn a_command_waits_in_its_own_tab_only() {
	let mut wb = Workbench::new();
	quick_answers(&mut wb);
	let other = wb.create_tab(Some("other".into())).unwrap();
	wb.push_approval(shell(other, 9));
	wb.select(DEFAULT_SESSION_ID);
	assert!(wb.active_approval().is_none());
	assert_eq!(
		wb.route_key(key(KeyCode::Char('y'), KeyModifiers::NONE)),
		KeyRoute::Ignored,
		"the main tab types on"
	);
	wb.select(other);
	assert_eq!(wb.active_approval().map(|request| request.id), Some(9));
	wb.resolve_approval(other, 9);
	wb.sync_approvals(vec![shell(other, 10)]);
	assert_eq!(wb.active_approval().map(|request| request.id), Some(10));
}

#[test]
fn default_workbench_has_one_main_tab() {
	let wb = Workbench::new();
	assert_eq!(wb.tabs().len(), 1);
	assert_eq!(wb.active_id(), DEFAULT_SESSION_ID);
	assert_eq!(wb.active().title, "main");
	assert_eq!(wb.output_session(), DEFAULT_SESSION_ID);
	assert!(wb.has_session(DEFAULT_SESSION_ID));
}

#[test]
fn tabs_create_switch_select_rename_and_refuse_unsafe_close() {
	let mut wb = Workbench::new();
	let a = wb.create_tab(Some(" agent ".to_string())).unwrap();
	assert_eq!(wb.active().title, "agent");
	let b = wb.create_tab(None).unwrap();
	assert_eq!(wb.tabs().len(), 3);
	assert_eq!(wb.switch_prev(), a);
	assert_eq!(wb.switch_next(), b);
	assert!(wb.select(DEFAULT_SESSION_ID));
	assert_eq!(wb.active_id(), DEFAULT_SESSION_ID);
	assert!(!wb.select(9999));
	assert!(wb.rename(b, "refinery"));
	assert_eq!(wb.tabs()[2].title, "refinery");
	assert!(wb.close(DEFAULT_SESSION_ID));
	assert_eq!(wb.tabs().len(), 2);
	assert!(wb.set_running(b, true));
	assert!(!wb.close(b), "running tab must refuse close");
	assert!(wb.set_running(b, false));
	assert!(wb.close(b));
	assert!(!wb.has_session(b));
}

#[test]
fn tab_counts_go_to_a_place_or_back_a_way() {
	let mut wb = Workbench::new();
	let second = wb.create_tab(None).unwrap();
	let third = wb.create_tab(None).unwrap();
	assert_eq!(wb.tab_at(2), second);
	assert_eq!(
		wb.tab_at(99),
		third,
		"a count past the end lands on the last tab"
	);
	assert_eq!(wb.tab_at(0), DEFAULT_SESSION_ID);
	assert_eq!(wb.tab_back(1), second, "from the last tab, back one");
	wb.select(DEFAULT_SESSION_ID);
	assert_eq!(wb.tab_back(1), third, "round the end from the first");
	assert_eq!(wb.tab_back(2), second);
	assert_eq!(
		wb.tab_back(9),
		DEFAULT_SESSION_ID,
		"a count past the end is a whole turn"
	);

	wb.handle_command("/tabnext 2");
	assert_eq!(wb.active_id(), second);
	wb.handle_command("/tabnext 0");
	assert_eq!(wb.active_id(), third, "no place is the next tab");
	wb.handle_command("/tabprev 2");
	assert_eq!(wb.active_id(), DEFAULT_SESSION_ID);
	wb.handle_command("/tablast");
	assert_eq!(wb.active_id(), third);
	wb.handle_command("/tab first");
	assert_eq!(wb.active_id(), DEFAULT_SESSION_ID);
	wb.handle_command("/tab next 3");
	assert_eq!(wb.active_id(), third);
}

#[test]
fn closing_last_tab_is_refused() {
	let mut wb = Workbench::new();
	assert!(!wb.close_active());
	assert_eq!(wb.tabs().len(), 1);
}

#[test]
fn max_tabs_is_enforced() {
	let mut wb = Workbench::new();
	for _ in 1..MAX_TABS {
		assert!(wb.create_tab(None).is_some());
	}
	assert_eq!(wb.tabs().len(), MAX_TABS);
	assert!(wb.create_tab(None).is_none());
}

#[test]
fn switching_clears_unread_and_tracks_flags() {
	let mut wb = Workbench::new();
	let id = wb.create_tab(Some("work".to_string())).unwrap();
	assert!(wb.select(DEFAULT_SESSION_ID));
	assert!(wb.mark_unread(id));
	assert!(wb.set_queued(id, 3));
	assert!(wb.set_draft(id, true));
	assert_eq!(wb.tabs()[1].unread, 1);
	assert!(wb.select(id));
	assert_eq!(wb.active().unread, 0);
	assert_eq!(wb.active().queued, 3);
	assert!(wb.active().has_draft);
}

#[test]
fn palette_filters_moves_and_selects() {
	let mut wb = Workbench::new();
	assert_eq!(
		wb.route_key(key(KeyCode::F(2), KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::OpenPalette)
	);
	wb.apply_action(WorkbenchAction::OpenPalette);
	assert!(wb.palette().open);
	for ch in "convoy".chars() {
		assert_eq!(
			wb.route_key(key(KeyCode::Char(ch), KeyModifiers::NONE)),
			KeyRoute::Consumed
		);
	}
	let matches = wb.palette().matches();
	assert_eq!(
		matches.len(),
		2,
		"the convoy command, and the swarm one whose summary names convoys"
	);
	assert_eq!(matches[0].command, "/convoy");
	assert_eq!(
		wb.route_key(key(KeyCode::Enter, KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::Command("/convoy".to_string()))
	);
	assert!(!wb.palette().open);
}

#[test]
fn palette_arrows_wrap_and_esc_closes_without_action() {
	let mut wb = Workbench::new();
	wb.palette_mut().open();
	let len = wb.palette().matches().len();
	assert_eq!(
		wb.route_key(key(KeyCode::Up, KeyModifiers::NONE)),
		KeyRoute::Consumed
	);
	assert_eq!(wb.palette().selection, len - 1);
	wb.palette_mut().move_down(len);
	assert_eq!(wb.palette().selection, 0);
	assert_eq!(
		wb.route_key(key(KeyCode::Esc, KeyModifiers::NONE)),
		KeyRoute::Consumed
	);
	assert!(!wb.palette().open);
}

#[test]
fn global_keys_route_without_conflicting_with_alt() {
	let mut wb = Workbench::new();
	assert_eq!(
		wb.route_key(key(KeyCode::Char('t'), KeyModifiers::CONTROL)),
		KeyRoute::Action(WorkbenchAction::NewTab(None))
	);
	assert_eq!(
		wb.route_key(key(KeyCode::Tab, KeyModifiers::CONTROL)),
		KeyRoute::Action(WorkbenchAction::NextTab)
	);
	assert_eq!(
		wb.route_key(key(KeyCode::BackTab, KeyModifiers::SHIFT)),
		KeyRoute::Action(WorkbenchAction::PrevTab)
	);
	assert_eq!(
		wb.route_key(key(KeyCode::F(3), KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::ToggleOps)
	);
	assert!(!wb.ops_open());
	wb.apply_action(WorkbenchAction::ToggleOps);
	assert!(wb.ops_open());
	assert_eq!(
		wb.route_key(key(KeyCode::Char('t'), KeyModifiers::ALT)),
		KeyRoute::Ignored
	);
}

#[test]
fn command_protocol_matches_composer_keys() {
	let mut wb = Workbench::new();
	assert!(wb.handle_command("/tabnew alpha"));
	assert_eq!(wb.active().title, "alpha");
	assert!(wb.handle_command("/tabnext"));
	assert!(wb.handle_command("/tabprev"));
	assert!(wb.handle_command("/tabs"));
	assert!(!wb.handle_command("/tasks"));
}

#[test]
fn exact_width_chrome_is_unicode_safe_at_narrow_and_wide_widths() {
	let mut wb = Workbench::new();
	let id = wb.create_tab(Some("café 会话".to_string())).unwrap();
	wb.set_running(id, true);
	let queued = vec!["x".to_string()];
	let status = StatusSnapshot {
		workspace: "café-checkout",
		model: "glm",
		tool_count: 6,
		message_count: 2,
		verbosity: super::super::state::Verbosity::Verbose,
		session_cost: 0.01,
		max_session_cost_usd: Some(2.0),
		session_unpriced: 0,
		session_tokens: 100,
		session_cached_tokens: 0,
		queued_prompts: 1,
		queued_items: &queued,
		active_subagents: 1,
		queued_subagents: 2,
		completed_subagents: 3,
		unverified_files: 0,
		turn: None,
	};
	for width in [10u16, 24, 80, 120] {
		for line in build_ops_drawer(&wb, &status, width) {
			assert_eq!(line.width(), width as usize);
		}
		wb.palette_mut().open();
		for line in build_palette_lines(wb.palette(), width) {
			assert_eq!(line.width(), width as usize);
		}
		wb.palette_mut().close();
	}
	// Creating a tab selects it, so the running tab is the active one: nothing elsewhere.
	assert_eq!(
		wb.tab_summary(),
		Some(TabSummary {
			index: 2,
			total: 2,
			activity_elsewhere: false
		})
	);
	wb.set_running(DEFAULT_SESSION_ID, true);
	assert!(wb.tab_summary().is_some_and(|t| t.activity_elsewhere));
	assert_eq!(Workbench::new().tab_summary(), None);
}
#[test]
fn the_picker_opens_on_the_tab_that_is_waiting_and_switches_on_enter() {
	let mut wb = Workbench::new();
	let other = wb.create_tab(Some("research".into())).unwrap();
	let third = wb.create_tab(Some("review".into())).unwrap();
	wb.select(DEFAULT_SESSION_ID);
	wb.push_approval(shell(other, 11));
	assert_eq!(
		wb.route_key(key(KeyCode::F(4), KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::OpenPicker)
	);
	wb.apply_action(WorkbenchAction::OpenPicker);
	assert!(wb.picker().open);
	assert_eq!(wb.picker().selection, 1, "the row that needs the user");
	assert_eq!(
		wb.route_key(key(KeyCode::Down, KeyModifiers::NONE)),
		KeyRoute::Consumed
	);
	assert_eq!(wb.picker().selection, 2);
	assert_eq!(
		wb.route_key(key(KeyCode::Enter, KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::SelectTab(third))
	);
	assert!(!wb.picker().open);
}

#[test]
fn jumping_goes_to_the_oldest_waiting_tab_and_nowhere_when_nothing_waits() {
	let mut wb = Workbench::new();
	let other = wb.create_tab(Some("research".into())).unwrap();
	let third = wb.create_tab(Some("review".into())).unwrap();
	wb.select(DEFAULT_SESSION_ID);
	assert_eq!(wb.waiting_elsewhere(), None);
	wb.apply_action(WorkbenchAction::JumpToWaiting);
	assert_eq!(
		wb.active_id(),
		DEFAULT_SESSION_ID,
		"nothing waits, nothing moves"
	);

	wb.push_approval(shell(third, 12));
	wb.push_approval(shell(other, 11));
	assert_eq!(
		wb.waiting_elsewhere(),
		Some(third),
		"the call that has waited longest, not the lowest id"
	);
	wb.apply_action(WorkbenchAction::JumpToWaiting);
	assert_eq!(wb.active_id(), third);

	// The other tab still waits, so the next jump goes there.
	assert_eq!(wb.waiting_elsewhere(), Some(other));
	wb.apply_action(WorkbenchAction::JumpToWaiting);
	assert_eq!(wb.active_id(), other);

	// Once the other tab's call is answered, the only one left waiting is in the tab on
	// screen, and a jump has nowhere to go.
	wb.resolve_approval(third, 12);
	assert!(wb.active_approval().is_some());
	assert_eq!(wb.waiting_elsewhere(), None);
	wb.apply_action(WorkbenchAction::JumpToWaiting);
	assert_eq!(wb.active_id(), other);
}

#[test]
fn the_picker_names_the_tab_that_waits_and_shows_what_each_tab_holds() {
	let mut wb = Workbench::new();
	let other = wb.create_tab(Some("research".into())).unwrap();
	wb.select(DEFAULT_SESSION_ID);
	assert!(wb.set_facts(
		other,
		TabFacts {
			messages: 12,
			tokens: 12_405,
			cost: 0.0123,
		}
	));
	assert!(!wb.set_facts(999, TabFacts::default()));
	wb.push_approval(shell(other, 13));
	wb.apply_action(WorkbenchAction::OpenPicker);
	let text = build_picker_lines(&wb, 120)
		.into_iter()
		.map(|line| line.to_string())
		.collect::<String>();
	for expected in [
		"research",
		"waiting for you",
		"12 msgs",
		"12,405 tok",
		"$0.01230",
	] {
		assert!(text.contains(expected), "missing {expected:?} in {text:?}");
	}
}

#[test]
fn picker_rows_are_exact_width_and_the_window_follows_the_selection() {
	let mut wb = Workbench::new();
	for _ in 1..MAX_TABS {
		wb.create_tab(Some("café 会话".to_string())).unwrap();
	}
	let facts_tab = wb.tabs()[3].id;
	wb.set_facts(
		facts_tab,
		TabFacts {
			messages: 7,
			tokens: 1_500_000,
			cost: 1.5,
		},
	);
	let waiting_tab = wb.tabs()[9].id;
	wb.push_approval(shell(waiting_tab, 14));
	wb.apply_action(WorkbenchAction::OpenPicker);
	assert_eq!(wb.picker().selection, 9);
	for width in [10u16, 24, 80, 120] {
		for line in build_picker_lines(&wb, width) {
			assert_eq!(line.width(), width as usize);
		}
	}
	// Sixteen tabs do not fit in one window; the selected row is still in it.
	for _ in 0..6 {
		wb.route_key(key(KeyCode::Down, KeyModifiers::NONE));
	}
	assert_eq!(wb.picker().selection, 15);
	let text = build_picker_lines(&wb, 120)
		.into_iter()
		.map(|line| line.to_string())
		.collect::<String>();
	assert!(text.contains("9–16 of 16"), "{text}");
}

#[test]
fn the_picker_and_jump_keys_work_while_a_call_waits() {
	let mut wb = Workbench::new();
	quick_answers(&mut wb);
	let other = wb.create_tab(Some("research".into())).unwrap();
	wb.select(DEFAULT_SESSION_ID);
	ask(&mut wb);
	wb.push_approval(shell(other, 15));
	assert_eq!(
		wb.route_key(key(KeyCode::F(5), KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::JumpToWaiting)
	);
	assert!(wb.active_approval().is_some(), "a jump is not an answer");
	assert_eq!(
		wb.route_key(key(KeyCode::F(4), KeyModifiers::NONE)),
		KeyRoute::Action(WorkbenchAction::OpenPicker)
	);
}
