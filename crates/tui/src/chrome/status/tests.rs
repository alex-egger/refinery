use super::super::composer::{
	build_composer_bottom_border, build_composer_top_border, composer_border_color,
};
use super::*;
use crate::state::Verbosity;

fn snapshot<'a>(queued_items: &'a [String]) -> StatusSnapshot<'a> {
	StatusSnapshot {
		workspace: "refinery",
		model: "z-ai/glm-5.3",
		tool_count: 16,
		message_count: 4,
		verbosity: Verbosity::Verbose,
		session_cost: 0.00412,
		max_session_cost_usd: None,
		session_unpriced: 0,
		session_tokens: 12_405,
		session_cached_tokens: 0,
		queued_prompts: 1,
		queued_items,
		active_subagents: 0,
		queued_subagents: 0,
		completed_subagents: 0,
		unverified_files: 2,
		turn: None,
	}
}

#[test]
fn composer_borders_and_status_line_match_exact_terminal_width() {
	let composer = Composer::default();
	let queued = vec!["run cargo test".to_string()];
	let snapshot = snapshot(&queued);
	let b_col = composer_border_color(composer.mode());

	for width in [42u16, 80, 120] {
		let top = build_composer_top_border(width, b_col);
		let bot = build_composer_bottom_border(width, b_col);
		let status = build_status_line(&composer, &snapshot, None, width, 3, true, None);

		assert_eq!(top.width(), width as usize);
		assert_eq!(bot.width(), width as usize);
		assert_eq!(status.width(), width as usize);
	}
}

#[test]
fn narrow_status_line_keeps_the_facts_on_the_right() {
	let composer = Composer::default();
	let queued = Vec::new();
	let snapshot = snapshot(&queued);
	let wide = build_status_line(&composer, &snapshot, None, 120, 0, true, None).to_string();
	let narrow = build_status_line(&composer, &snapshot, None, 24, 0, true, None).to_string();

	assert!(wide.contains("glm-5.3"));
	assert!(wide.contains("12,405 tok"));
	assert!(wide.contains("$0.0041"));
	assert!(narrow.contains("$0.0041"), "{narrow:?}");
	assert!(!narrow.contains("alt+enter"), "{narrow:?}");
}

#[test]
fn tab_summary_shows_only_with_several_tabs() {
	let composer = Composer::default();
	let queued = Vec::new();
	let snapshot = snapshot(&queued);
	let one = build_status_line(&composer, &snapshot, None, 120, 0, true, None).to_string();
	let two = build_status_line(
		&composer,
		&snapshot,
		Some(TabSummary {
			index: 1,
			total: 3,
			activity_elsewhere: true,
		}),
		120,
		0,
		true,
		None,
	)
	.to_string();

	assert!(!one.contains("tabs"));
	assert!(two.contains("1/3 tabs"));
	assert!(two.contains("▶"));
}

#[test]
fn a_waiting_ruling_takes_the_hints_place_until_the_table_is_ruled() {
	let composer = Composer::default();
	let queued = Vec::new();
	let snapshot = snapshot(&queued);
	let waiting = build_status_line(
		&composer,
		&snapshot,
		None,
		160,
		0,
		true,
		Some("awaiting your ruling (2 left): `<n> ok|part|fail - reason`, one a line"),
	)
	.to_string();
	assert!(
		waiting.contains("awaiting your ruling (2 left)"),
		"{waiting:?}"
	);
	assert!(
		!waiting.contains("alt+enter"),
		"the key hints stand down: {waiting:?}"
	);
	let cleared =
		build_status_line(&composer, &snapshot, None, 160, 0, true, None).to_string();
	assert!(cleared.contains("alt+enter"), "{cleared:?}");
}

#[test]
fn spend_label_shows_the_cap_when_set() {
	assert_eq!(spend_label(0.5, None, 0), "$0.5000");
	assert_eq!(spend_label(0.5, Some(5.0), 0), "$0.5000/$5.00");
	// Nothing spent and no cap to measure it against: no figure at all.
	assert_eq!(spend_label(0.0, None, 0), "");
	assert_eq!(spend_label(0.0, Some(5.0), 0), "$0.0000/$5.00");
	assert_eq!(short_model("moonshotai/kimi-k3.1-pro"), "kimi-k3.1-pro");
}

#[test]
fn spend_label_counts_the_calls_the_dollars_leave_out_and_stays_short() {
	assert_eq!(spend_label(0.5, None, 3), "$0.5000 +3");
	assert_eq!(spend_label(0.5, Some(5.0), 12), "$0.5000/$5.00 +12");
	// A session on a hosted model that priced nothing still has something to say.
	assert_eq!(spend_label(0.0, None, 1), "$0.0000 +1");
	assert_eq!(spend_label(0.0, Some(5.0), 2), "$0.0000/$5.00 +2");
}
