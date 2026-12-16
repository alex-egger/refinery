//! The lines each kind of live part shows before it is committed to the transcript.
//!
//! A live part is drawn as its lead rows, then the detail rows that follow them. The lead is
//! kept when space is short; only the tail of the detail is drawn.

use std::time::Duration;

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use super::streaming_json_preview;
use super::{compact_json_summary, first_line, markdown_to_owned_lines, sanitize_text};
use crate::{
	cards::tool,
	host::SubagentRow,
	state::{LivePart, TurnUiState, format_duration},
	theme::{
		ACCENT_WARN, FLAME, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED, THINK_VIOLET,
		format_tokens, smooth_progress_bar,
	},
};

/// What a live part shows: the lead rows, then the detail rows that follow them.
pub(super) type LiveLines = (Vec<Line<'static>>, Vec<Line<'static>>);

/// The styles every kind of live part draws with.
struct Styles {
	accent: Style,
	dim: Style,
	muted: Style,
	body: Style,
	thinking: Style,
}

impl Styles {
	fn new() -> Self {
		Self {
			accent: Style::default().fg(FLAME).add_modifier(Modifier::BOLD),
			dim: Style::default().fg(TEXT_DIM),
			muted: Style::default().fg(TEXT_MUTED),
			body: Style::default().fg(TEXT_BODY),
			thinking: Style::default()
				.fg(THINK_VIOLET)
				.add_modifier(Modifier::ITALIC),
		}
	}
}

/// The lines a live part shows, or `None` when it shows nothing at all.
pub(super) fn live_lines(turn: &TurnUiState, width: u16) -> Option<LiveLines> {
	let styles = Styles::new();
	match &turn.live {
		LivePart::None => subagent_lines(&crate::host::subagents(), width, &styles),
		LivePart::Reasoning { text } => Some(reasoning_lines(text, &styles)),
		LivePart::ToolArgs { name, json } => Some(tool_args_lines(name, json, &styles)),
		LivePart::Text { markdown } => text_lines(markdown, width),
		LivePart::Backoff {
			label,
			provider,
			summary,
			attempt,
			max_attempts,
			remaining,
			total,
		} => Some(backoff_lines(
			Backoff {
				label,
				provider: provider.as_deref(),
				summary,
				attempt: *attempt,
				max_attempts: *max_attempts,
				remaining: *remaining,
				total: *total,
			},
			width,
			&styles,
		)),
	}
}

/// With no live part of its own, the turn's subagents are what there is to show: a head that
/// counts them, then one telemetry row and the first line of the prompt for each. The rows are
/// given, so this is what a source's rows become and not where they come from.
fn subagent_lines(records: &[SubagentRow], width: u16, styles: &Styles) -> Option<LiveLines> {
	let live: Vec<_> = records
		.iter()
		.filter(|r| matches!(r.status.as_str(), "running" | "queued"))
		.collect();
	if live.is_empty() {
		// Tool activity and the phase are already on the status line.
		return None;
	}
	let running = live.iter().filter(|r| r.status == "running").count();
	let queued = live.len() - running;
	let head = Line::from(vec![
		tool("● "),
		Span::styled(
			match (running, queued) {
				(0, 1) => "1 subagent queued".to_string(),
				(0, q) => format!("{q} subagents queued"),
				(1, 0) => "1 subagent running".to_string(),
				(n, 0) => format!("{n} subagents running"),
				(n, q) => format!("{n} subagents running · {q} queued"),
			},
			styles.body,
		),
	]);

	// One line of live telemetry per subagent, then the first line of its prompt.
	let preview_cap = usize::from(width).saturating_sub(8).clamp(20, 100);
	let mut rows = Vec::new();
	for r in live.iter().take(6) {
		let short_model = r.model.rsplit('/').next().unwrap_or(&r.model);
		rows.push(Line::from(vec![
			Span::styled(format!("  #{:<4} ", r.id), styles.dim),
			Span::styled(format!("{:<10} ", r.role), styles.body),
			Span::styled(format!("{:<14} ", short_model), styles.muted),
			Span::styled(
				r.status.clone(),
				if r.status == "running" {
					styles.accent
				} else {
					styles.muted
				},
			),
			Span::styled(format!(" · turn {}", r.turns_used.max(1)), styles.dim),
			Span::styled(
				format!(
					" · {}",
					format_duration(Duration::from_millis(r.elapsed_ms))
				),
				styles.dim,
			),
			Span::styled(
				format!(" · {} tok", format_tokens(r.tokens_used)),
				styles.dim,
			),
		]));
		rows.push(Line::from(vec![
			Span::styled("     ", styles.dim),
			Span::styled(first_line(&r.prompt, preview_cap), styles.muted),
		]));
	}
	Some((vec![head], rows))
}

/// Only the last rows of a long think stream; the row cap trims the rest once the lines have
/// wrapped.
fn reasoning_lines(text: &str, styles: &Styles) -> LiveLines {
	const KEPT_LINES: usize = 12;
	let clean = sanitize_text(text.trim_matches('\n'));
	let lines: Vec<&str> = clean.lines().collect();
	let hidden = lines.len().saturating_sub(KEPT_LINES);
	let rows = lines[hidden..]
		.iter()
		.enumerate()
		.map(|(idx, l)| {
			let lead = if idx == 0 && hidden > 0 { "… " } else { "" };
			Line::from(Span::styled(format!("{lead}{l}"), styles.thinking))
		})
		.collect();
	(Vec::new(), rows)
}

/// The tool's name, then its arguments as they will read once parsed — or, while they are
/// still arriving, roughly as they will.
fn tool_args_lines(name: &str, json: &str, styles: &Styles) -> LiveLines {
	let label = if name.is_empty() { "tool call" } else { name };
	let preview = match serde_json::from_str::<serde_json::Value>(json) {
		Ok(args) => compact_json_summary(&args, 220),
		Err(_) => streaming_json_preview(json, 220),
	};
	let mut head = vec![
		tool("● "),
		Span::styled(
			label.to_string(),
			Style::default()
				.fg(TEXT_BRIGHT)
				.add_modifier(Modifier::BOLD),
		),
	];
	if !preview.is_empty() {
		head.push(Span::raw("  "));
		head.push(Span::styled(preview, styles.muted));
	}
	(vec![Line::from(head)], Vec::new())
}

fn text_lines(markdown: &str, width: u16) -> Option<LiveLines> {
	if markdown.trim().is_empty() {
		return None;
	}
	let clean = sanitize_text(markdown.trim_matches('\n'));
	Some((Vec::new(), markdown_to_owned_lines(&clean, width)))
}

/// The retry a turn is waiting on, borrowed from the live part that carries it.
struct Backoff<'a> {
	label: &'a str,
	provider: Option<&'a str>,
	summary: &'a str,
	attempt: u32,
	max_attempts: u32,
	remaining: Duration,
	total: Duration,
}

/// The retry being waited on: what it is, how far along, and how long is left.
fn backoff_lines(backoff: Backoff<'_>, width: u16, styles: &Styles) -> LiveLines {
	let via = backoff
		.provider
		.map(|p| format!(" · {p}"))
		.unwrap_or_default();
	let head = Line::from(vec![
		Span::styled(
			format!("▲ retry {}/{}", backoff.attempt, backoff.max_attempts),
			Style::default()
				.fg(ACCENT_WARN)
				.add_modifier(Modifier::BOLD),
		),
		Span::styled(format!(" · {}{via}", backoff.label), styles.muted),
	]);
	let total_s = backoff.total.as_secs_f32().max(0.001);
	let ratio = (1.0 - (backoff.remaining.as_secs_f32() / total_s)).clamp(0.0, 1.0);
	let bar_w = usize::from(width.saturating_sub(44)).clamp(10, 34);

	let mut bar = smooth_progress_bar(bar_w, ratio);
	bar.push(Span::styled(
		format!("  {:.1}s left", backoff.remaining.as_secs_f32()),
		styles.muted,
	));
	bar.push(Span::styled("   alt+r retry now · esc cancel", styles.dim));

	(
		vec![head],
		vec![
			Line::from(bar),
			Line::from(Span::styled(sanitize_text(backoff.summary), styles.dim)),
		],
	)
}

#[cfg(test)]
mod tests;
