//! The single status line under the input box, with its span-clipping helpers.

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use crate::loop_v1::tui::{
	composer::{Composer, VimMode},
	state::{SPINNER_FRAMES, StatusSnapshot, TurnUiState, format_duration},
	theme::{
		ACCENT_OK, ACCENT_WARN, BRAND_CYAN, TEXT_BODY, TEXT_DIM, TEXT_MUTED, format_tokens,
	},
	workbench::TabSummary,
};

/// Build the one status line under the input box: what is happening (or which keys apply) on
/// the left when `hints` is set (the deck over the box carries them otherwise), session facts
/// on the right. When the tab's game waits for a ruling, its ask takes the hints' place until
/// every move is ruled. When the line is too narrow, the facts on the right are kept and whole
/// hints are dropped from the left; if the facts alone do not fit, the least important fact goes
/// first.
pub(crate) fn build_status_line(
	composer: &Composer,
	status: &StatusSnapshot<'_>,
	tabs: Option<TabSummary>,
	width: u16,
	tick: usize,
	hints: bool,
	game_ruling: Option<&str>,
) -> Line<'static> {
	let dim = Style::default().fg(TEXT_DIM);
	let muted = Style::default().fg(TEXT_MUTED);

	let mut left = vec![Span::raw(" ")];
	// Hints are kept as whole groups so a narrow line can drop them without leaving a
	// dangling separator behind.
	let mut groups: Vec<[Span<'static>; 3]> = Vec::new();
	match status.turn {
		Some(turn) if hints => {
			let spinner = SPINNER_FRAMES[tick % SPINNER_FRAMES.len()];
			left.push(Span::styled(
				spinner,
				Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
			));
			left.push(Span::raw(" "));
			left.push(Span::styled(
				turn_activity(turn, status),
				Style::default().fg(TEXT_BODY),
			));
			left.push(Span::styled(
				format!(" · {}", format_duration(turn.started_at.elapsed())),
				muted,
			));
			if turn.step > 1 {
				left.push(Span::styled(
					format!(" · step {}/{}", turn.step, turn.max_steps),
					dim,
				));
			}
			if status.queued_prompts > 0 {
				left.push(Span::styled(
					format!(" · {} queued", status.queued_prompts),
					dim,
				));
			}
			groups.push([
				Span::raw("   "),
				Span::styled("esc", muted),
				Span::styled(" interrupt", dim),
			]);
		}
		None if hints => {
			if let Some(pending) = composer.pending_keys() {
				left.push(Span::styled(
					format!("{pending}… "),
					Style::default()
						.fg(ACCENT_WARN)
						.add_modifier(Modifier::BOLD),
				));
			}
			if let Some(ask) = game_ruling {
				// A game is waiting on this tab, and the next line typed is a ruling, not a
				// prompt. It says so where the key hints usually sit, until the table is ruled.
				groups.push([
					Span::raw(" "),
					Span::styled(
						ask.to_string(),
						Style::default()
							.fg(ACCENT_WARN)
							.add_modifier(Modifier::BOLD),
					),
					Span::styled(String::new(), dim),
				]);
			} else {
				for (idx, (key, desc)) in composer.hints().iter().enumerate() {
					let separator = if idx == 0 {
						Span::raw(" ")
					} else {
						Span::styled(" · ", dim)
					};
					groups.push([
						separator,
						Span::styled((*key).to_string(), muted),
						Span::styled(format!(" {desc}"), dim),
					]);
				}
			}
			if let Some((idx, total)) = composer.history_position() {
				left.push(Span::styled(format!("   hist {idx}/{total}"), dim));
			}
		}
		_ => {}
	}

	let effective_cost = status.session_cost + status.live_turn_cost();
	let near_cap = status
		.max_session_cost_usd
		.is_some_and(|cap| cap > 0.0 && effective_cost / cap >= 0.8);
	let mut spend_style = Style::default().fg(if near_cap { ACCENT_WARN } else { ACCENT_OK });
	if near_cap {
		spend_style = spend_style.add_modifier(Modifier::BOLD);
	}

	// Facts in ascending order of importance, so a narrow line sheds the first ones.
	let mut facts: Vec<Span<'static>> = Vec::new();
	if composer.mode() == VimMode::Normal {
		let (line, col) = composer.cursor_line_col();
		facts.push(Span::styled(format!("{line}:{col}"), muted));
	}
	if status.session_cached_tokens > 0 {
		let total = status.session_tokens + status.session_cached_tokens;
		let pct = (status.session_cached_tokens as f64 / total as f64 * 100.0).round() as u64;
		facts.push(Span::styled(format!("{pct}% cached"), muted));
	}
	if let Some(tabs) = tabs {
		facts.push(Span::styled(
			format!(
				"{}/{} tabs{}",
				tabs.index,
				tabs.total,
				if tabs.activity_elsewhere { " ▶" } else { "" }
			),
			muted,
		));
	}
	if status.unverified_files > 0 {
		facts.push(Span::styled(
			format!("▲ {} unverified", status.unverified_files),
			Style::default().fg(ACCENT_WARN),
		));
	}
	facts.push(Span::styled(status.verbosity.label(), muted));
	facts.push(Span::styled(short_model(status.model).to_string(), muted));
	if status.session_tokens > 0 {
		facts.push(Span::styled(
			format!("{} tok", format_tokens(status.session_tokens)),
			muted,
		));
	}
	let spend = spend_label(effective_cost, status.max_session_cost_usd);
	if !spend.is_empty() {
		facts.push(Span::styled(spend, spend_style));
	}

	// Keep the longest suffix of facts that fits on its own.
	let mut start = 0;
	while start < facts.len().saturating_sub(1)
		&& spanned_width(&facts[start..]) + 1 > usize::from(width)
	{
		start += 1;
	}
	let mut right: Vec<Span<'static>> = Vec::new();
	for (idx, fact) in facts[start..].iter().enumerate() {
		if idx > 0 {
			right.push(Span::styled("  ", dim));
		}
		right.push(fact.clone());
	}
	right.push(Span::raw(" "));

	// Fill the left side with hints while keeping a real gap before the facts.
	let right_w: usize = right.iter().map(Span::width).sum();
	let budget = (usize::from(width))
		.saturating_sub(right_w)
		.saturating_sub(MIN_GAP);
	let mut used: usize = left.iter().map(Span::width).sum();
	for group in groups {
		let group_w = group.iter().map(Span::width).sum::<usize>();
		if used + group_w > budget {
			break;
		}
		used += group_w;
		left.extend(group);
	}

	compose_bar(left, Vec::new(), right, width as usize)
}

/// Columns always left empty between the hints and the facts.
const MIN_GAP: usize = 4;

/// Display width of spans separated by two columns.
fn spanned_width(spans: &[Span<'static>]) -> usize {
	spans.iter().map(Span::width).sum::<usize>() + 2 * spans.len().saturating_sub(1)
}

/// Keys that apply right now, by mode.
pub(crate) fn mode_hints(mode: VimMode) -> &'static [(&'static str, &'static str)] {
	match mode {
		VimMode::Insert => &[
			("esc", "normal"),
			("enter", "send"),
			("alt+enter", "newline"),
			("ctrl+t", "new tab"),
			("/help", "commands"),
		],
		VimMode::Normal => &[
			("i", "insert"),
			("hjkl", "move"),
			("dd/y/p", "edit"),
			("u", "undo"),
			(":", "command"),
		],
		VimMode::Command => &[("enter", "run"), ("esc", "normal")],
	}
}

/// One short phrase for what the active turn is doing.
fn turn_activity(turn: &TurnUiState, status: &StatusSnapshot<'_>) -> String {
	let records = crate::loop_v1::swarm::delegate::list_subagent_records();
	let running = records.iter().filter(|r| r.status == "running").count();
	if running > 0 {
		return format!(
			"{running} subagent{} running",
			if running == 1 { "" } else { "s" }
		);
	}
	if status.queued_subagents > 0 {
		return format!("{} subagents queued", status.queued_subagents);
	}
	if let Some(tool) = turn.active_tools.last() {
		let elapsed = format_duration(tool.started_at.elapsed());
		if turn.active_tools.len() > 1 {
			return format!(
				"running {} (+{}) · {elapsed}",
				tool.name,
				turn.active_tools.len() - 1
			);
		}
		return format!("running {} · {elapsed}", tool.name);
	}
	turn.phase.clone()
}

fn short_model(model: &str) -> &str {
	model.rsplit('/').next().unwrap_or(model)
}

/// The session's spend, with its cap when one is set. Nothing is shown for a session that has
/// spent nothing and has no cap: the model on this machine never spends.
fn spend_label(cost: f64, cap: Option<f64>) -> String {
	if cost <= 0.0 && cap.is_none() {
		return String::new();
	}
	match cap {
		Some(cap) => format!("${cost:.4}/${cap:.2}"),
		None => format!("${cost:.4}"),
	}
}

/// Lay out `left` and flush-right `right` spans across exact `width` columns. When both do not
/// fit, whole spans are dropped from the end of `left` first, so the facts on the right survive.
fn compose_bar(
	left: Vec<Span<'static>>,
	center: Vec<Span<'static>>,
	right: Vec<Span<'static>>,
	width: usize,
) -> Line<'static> {
	if width == 0 {
		return Line::default();
	}

	let left_w: usize = left.iter().map(Span::width).sum();
	let right_w: usize = right.iter().map(Span::width).sum();

	if left_w + right_w > width {
		let budget = width.saturating_sub(right_w);
		let before = left.len();
		let trimmed = clip_spans_no_pad(left, budget);
		if trimmed.len() < before {
			return compose_bar(trimmed, Vec::new(), right, width);
		}
		return clip_spans_to_width(trimmed.into_iter().chain(right).collect(), width);
	}

	let gap = width - left_w - right_w;
	let mut out = left;

	if gap > 0 {
		if center.is_empty() {
			out.push(Span::raw(" ".repeat(gap)));
		} else {
			let fitted_center = clip_spans_no_pad(center, gap.saturating_sub(1));
			let center_w: usize = fitted_center.iter().map(Span::width).sum();
			out.extend(fitted_center);
			if center_w < gap {
				out.push(Span::raw(" ".repeat(gap - center_w)));
			}
		}
	}

	out.extend(right);
	Line::from(out)
}

fn clip_spans_no_pad(spans: Vec<Span<'static>>, max_w: usize) -> Vec<Span<'static>> {
	let mut out = Vec::new();
	let mut used = 0usize;
	for sp in spans {
		if used >= max_w {
			break;
		}
		let w = sp.width();
		if used + w <= max_w {
			used += w;
			out.push(sp);
		} else {
			break;
		}
	}
	out
}

/// Spans on one row, cut where the row ends.
pub(crate) fn clip_spans(spans: Vec<Span<'static>>, width: u16) -> Line<'static> {
	clip_spans_to_width(spans, usize::from(width))
}

pub(super) fn clip_spans_to_width(spans: Vec<Span<'static>>, width: usize) -> Line<'static> {
	let mut out = Vec::new();
	let mut used = 0usize;
	for sp in spans {
		if used >= width {
			break;
		}
		let w = sp.width();
		if used + w <= width {
			used += w;
			out.push(sp);
		} else {
			let remain = width - used;
			let mut acc = String::new();
			let mut acc_w = 0usize;
			for ch in sp.content.chars() {
				let cw = Span::raw(ch.to_string()).width();
				if acc_w + cw > remain {
					break;
				}
				acc.push(ch);
				acc_w += cw;
			}
			used += acc_w;
			if !acc.is_empty() {
				out.push(Span::styled(acc, sp.style));
			}
			break;
		}
	}
	if used < width {
		out.push(Span::raw(" ".repeat(width - used)));
	}
	Line::from(out)
}

#[cfg(test)]
mod tests {
	use super::super::composer::{
		build_composer_bottom_border, build_composer_top_border, composer_border_color,
	};
	use super::*;
	use crate::loop_v1::tui::state::Verbosity;

	fn snapshot<'a>(queued_items: &'a [String]) -> StatusSnapshot<'a> {
		StatusSnapshot {
			workspace: "refinery",
			model: "z-ai/glm-5.3",
			tool_count: 16,
			message_count: 4,
			verbosity: Verbosity::Verbose,
			session_cost: 0.00412,
			max_session_cost_usd: None,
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
		let wide =
			build_status_line(&composer, &snapshot, None, 120, 0, true, None).to_string();
		let narrow =
			build_status_line(&composer, &snapshot, None, 24, 0, true, None).to_string();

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
		let one =
			build_status_line(&composer, &snapshot, None, 120, 0, true, None).to_string();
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
		assert_eq!(spend_label(0.5, None), "$0.5000");
		assert_eq!(spend_label(0.5, Some(5.0)), "$0.5000/$5.00");
		// Nothing spent and no cap to measure it against: no figure at all.
		assert_eq!(spend_label(0.0, None), "");
		assert_eq!(spend_label(0.0, Some(5.0)), "$0.0000/$5.00");
		assert_eq!(short_model("moonshotai/kimi-k3.1-pro"), "kimi-k3.1-pro");
	}
}
