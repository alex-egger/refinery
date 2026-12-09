//! The left half of the status line: what the turn is doing, and the key hints that apply
//! right now. Hints are kept as whole groups so a narrow line can drop them without leaving
//! a dangling separator behind.

use ratatui::{
	style::{Modifier, Style},
	text::Span,
};

use crate::tui::{
	cards::{accent_bold, body},
	composer::Composer,
	state::{SPINNER_FRAMES, StatusSnapshot, TurnUiState, format_duration},
	theme::{ACCENT_WARN, TEXT_DIM, TEXT_MUTED},
};

/// A separator, a key, and what the key does: dropped together or not at all.
pub(super) type HintGroup = [Span<'static>; 3];

/// What the left of the line says: the activity spans, then the hint groups that follow them.
/// `hints` is set when the deck over the input box does not already carry them.
pub(super) fn activity_and_hints(
	composer: &Composer,
	status: &StatusSnapshot<'_>,
	tick: usize,
	hints: bool,
	game_ruling: Option<&str>,
) -> (Vec<Span<'static>>, Vec<HintGroup>) {
	let dim = Style::default().fg(TEXT_DIM);
	let muted = Style::default().fg(TEXT_MUTED);

	let mut left = vec![Span::raw(" ")];
	let mut groups: Vec<HintGroup> = Vec::new();
	match status.turn {
		Some(turn) if hints => {
			let spinner = SPINNER_FRAMES[tick % SPINNER_FRAMES.len()];
			left.push(accent_bold(spinner));
			left.push(Span::raw(" "));
			left.push(body(turn_activity(turn, status)));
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

	(left, groups)
}

/// One short phrase for what the active turn is doing.
fn turn_activity(turn: &TurnUiState, status: &StatusSnapshot<'_>) -> String {
	let records = crate::swarm::delegate::list_subagent_records();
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
