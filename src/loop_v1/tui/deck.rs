//! The status deck over the input box: what the agent is doing, and how full the context is.

use std::time::Duration;

use ratatui::{
	style::{Color, Modifier, Style},
	text::{Line, Span},
};

use crate::loop_v1::{models, tools::approval::ApprovalRequest};

use super::{
	composer::Composer,
	state::{LivePart, StatusSnapshot, TurnUiState, format_duration},
	theme::{
		ACCENT_ERR, ACCENT_WARN, BORDER_DIM, BRAND_CYAN, TEXT_BODY, TEXT_DIM, TEXT_MUTED,
		TOOL_GOLD, format_tokens, smooth_progress_bar_tinted,
	},
};

/// What the agent is "doing" while a thought forms. One every couple of seconds.
const REFINERY_VERBS: [&str; 12] = [
	"distilling",
	"cracking",
	"filtering",
	"blending",
	"pumping",
	"condensing",
	"separating",
	"sampling",
	"refining",
	"pressurizing",
	"catalyzing",
	"boiling",
];
const VERB_EVERY: Duration = Duration::from_millis(2500);
const CONTEXT_BAR: usize = 12;

/// Lines for the deck: the activity (or the keys that apply), the countdown while backing off,
/// and the context gauge. While a call waits on the user, the deck says so and carries the keys
/// that answer it instead of the interrupt.
pub(crate) fn build_deck_lines(
	composer: &Composer,
	status: &StatusSnapshot<'_>,
	waiting: Option<&ApprovalRequest>,
	context_tokens: usize,
	context_limit: Option<usize>,
) -> Vec<Line<'static>> {
	let dim = Style::default().fg(TEXT_DIM);
	let muted = Style::default().fg(TEXT_MUTED);

	let mut lines = Vec::new();
	match status.turn {
		Some(turn) => {
			let (lead, color) = match waiting {
				Some(_) => ("waiting for you".to_string(), ACCENT_WARN),
				None => activity(turn),
			};
			// A waiting call counts from when it started waiting, not from the turn's start.
			let elapsed = waiting.map_or_else(
				|| turn.started_at.elapsed(),
				|request| request.since.elapsed(),
			);
			let mut line = vec![
				mark(color),
				Span::styled(lead, Style::default().fg(color)),
				Span::styled(format!(" · {}", format_duration(elapsed)), muted),
			];
			if turn.step > 1 {
				line.push(Span::styled(
					format!(" · step {}/{}", turn.step, turn.max_steps),
					dim,
				));
			}
			if status.queued_prompts > 0 {
				line.push(Span::styled(
					format!(" · {} queued", status.queued_prompts),
					dim,
				));
			}
			line.push(Span::raw("   "));
			match waiting {
				Some(request) => {
					line.push(Span::styled("y", muted));
					line.push(Span::styled(" allow", dim));
					if request.remembers() {
						line.push(Span::styled(" · a", muted));
						line.push(Span::styled(" always", dim));
					}
					line.push(Span::styled(" · n", muted));
					line.push(Span::styled(" or esc refuse", dim));
				}
				None => {
					line.push(Span::styled("esc", muted));
					line.push(Span::styled(" interrupt", dim));
				}
			}
			lines.push(Line::from(line));

			if let LivePart::Backoff {
				label,
				provider,
				summary,
				remaining,
				total,
				..
			} = &turn.live
			{
				let total_s = total.as_secs_f32().max(0.001);
				let ratio = (1.0 - (remaining.as_secs_f32() / total_s)).clamp(0.0, 1.0);
				let mut bar = vec![mark(BORDER_DIM)];
				bar.extend(smooth_progress_bar_tinted(20, ratio, ACCENT_WARN));
				bar.push(Span::styled(
					format!("  {:.1}s left", remaining.as_secs_f32()),
					muted,
				));
				bar.push(Span::styled("   alt+r retry now", dim));
				lines.push(Line::from(bar));
				let via = provider
					.as_deref()
					.map(|p| format!(" ({p})"))
					.unwrap_or_default();
				lines.push(Line::from(vec![
					mark(BORDER_DIM),
					Span::styled(format!("{label}{via}: {summary}"), dim),
				]));
			}
		}
		None => {
			// A model coming down says how far it has got, above the keys that apply; the line
			// is drawn again on the frame tick, and goes when the download ends.
			if let Some(progress) = models::downloading() {
				lines.push(fetching_line(&progress));
			}
			let mut line = vec![mark(BORDER_DIM)];
			if let Some(pending) = composer.pending_keys() {
				line.push(Span::styled(
					format!("{pending}… "),
					Style::default()
						.fg(ACCENT_WARN)
						.add_modifier(Modifier::BOLD),
				));
			}
			for (idx, (key, desc)) in composer.hints().iter().enumerate() {
				let separator = if idx == 0 {
					Span::raw("")
				} else {
					Span::styled(" · ", dim)
				};
				line.push(separator);
				line.push(Span::styled((*key).to_string(), muted));
				line.push(Span::styled(format!(" {desc}"), dim));
			}
			lines.push(Line::from(line));
			if let Some((idx, total)) = composer.history_position() {
				lines.push(Line::from(vec![
					mark(BORDER_DIM),
					Span::styled(format!("history {idx}/{total}"), dim),
				]));
			}
		}
	}

	// Images read from the clipboard, waiting to go with the next prompt.
	if let Some(waiting) = composer.attachment_line() {
		lines.push(waiting);
	}

	if context_tokens > 0 {
		let ratio = context_limit
			.filter(|limit| *limit > 0)
			.map_or(0.0, |limit| context_tokens as f64 / limit as f64)
			as f32;
		let color = if ratio >= 0.9 {
			ACCENT_ERR
		} else if ratio >= 0.7 {
			ACCENT_WARN
		} else {
			BRAND_CYAN
		};
		let mut line = vec![mark(BORDER_DIM)];
		line.extend(smooth_progress_bar_tinted(
			CONTEXT_BAR,
			ratio.clamp(0.0, 1.0),
			color,
		));
		line.push(Span::styled(
			format!(
				" {} context",
				format_tokens(u64::try_from(context_tokens).unwrap_or(u64::MAX))
			),
			Style::default().fg(TEXT_BODY),
		));
		if let Some(limit) = context_limit.filter(|limit| *limit > 0) {
			line.push(Span::styled(
				format!(
					" · compacts at {}",
					format_tokens(u64::try_from(limit).unwrap_or(u64::MAX))
				),
				dim,
			));
		}
		lines.push(Line::from(line));
	}
	lines
}

/// The block every line of the deck stands behind: dark when idle, lit while something happens.
fn mark(color: Color) -> Span<'static> {
	Span::styled("▍ ", Style::default().fg(color))
}

/// The deck's line for a model being fetched: what is coming down, and how far it has got, in
/// the colours the deck uses for work.
fn fetching_line(progress: &models::Progress) -> Line<'static> {
	let gold = Style::default().fg(TOOL_GOLD);
	let pct = progress.done.saturating_mul(100) / progress.total.max(1);
	Line::from(vec![
		mark(TOOL_GOLD),
		Span::styled(format!("fetching {}", progress.model.id), gold),
		Span::styled(
			format!(" · {}", progress.file.at),
			Style::default().fg(TEXT_MUTED),
		),
		Span::styled(
			format!(
				" · {} of {}",
				models::size(progress.done),
				models::size(progress.total)
			),
			Style::default().fg(TEXT_MUTED),
		),
		Span::styled(format!(" · {pct}%"), Style::default().fg(TEXT_DIM)),
	])
}

/// One phrase for the turn: a refinery verb while it thinks, otherwise what it is running.
fn activity(turn: &TurnUiState) -> (String, Color) {
	if let LivePart::Backoff {
		label,
		provider,
		attempt,
		max_attempts,
		..
	} = &turn.live
	{
		let via = provider
			.as_deref()
			.map(|p| format!(" ({p})"))
			.unwrap_or_default();
		return (
			format!("rate limited on {label}{via} · retry {attempt}/{max_attempts}"),
			ACCENT_WARN,
		);
	}
	let running = crate::loop_v1::swarm::delegate::active_subagent_count();
	if running > 0 {
		return (
			format!(
				"{running} subagent{} out",
				if running == 1 { "" } else { "s" }
			),
			TOOL_GOLD,
		);
	}
	if let Some(tool) = turn.active_tools.last() {
		let extra = turn.active_tools.len().saturating_sub(1);
		return (
			match extra {
				0 => format!(
					"{} · {}",
					tool.name,
					format_duration(tool.started_at.elapsed())
				),
				_ => format!(
					"{} (+{extra}) · {}",
					tool.name,
					format_duration(tool.started_at.elapsed())
				),
			},
			TOOL_GOLD,
		);
	}
	let idx = (turn.started_at.elapsed().as_secs_f64() / VERB_EVERY.as_secs_f64()) as usize;
	(
		REFINERY_VERBS[idx % REFINERY_VERBS.len()].to_string(),
		BRAND_CYAN,
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_fetch_line_says_what_is_coming_down_and_how_far() {
		let model = models::find("lfm2.5-vl-450m").expect("the vision model");
		let progress = models::Progress {
			model,
			file: &model.files[6],
			done: 412_000_000,
			total: model.files[6].bytes,
		};
		assert_eq!(
			fetching_line(&progress).to_string(),
			"▍ fetching lfm2.5-vl-450m · model.safetensors · 412 MB of 897 MB · 45%"
		);
	}
}
