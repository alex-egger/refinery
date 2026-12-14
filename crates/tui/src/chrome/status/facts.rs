//! The right half of the status line: the session facts, least important first, and the
//! suffix of them that fits the line on its own.

use ratatui::{
	style::{Modifier, Style},
	text::Span,
};

use super::{short_model, spend_label};
use crate::{
	cards::warn,
	composer::{Composer, VimMode},
	state::StatusSnapshot,
	theme::{ACCENT_OK, ACCENT_WARN, TEXT_DIM, TEXT_MUTED, format_tokens},
	workbench::TabSummary,
};

/// Display width of spans separated by two columns.
fn spanned_width(spans: &[Span<'static>]) -> usize {
	spans.iter().map(Span::width).sum::<usize>() + 2 * spans.len().saturating_sub(1)
}

/// The session facts in ascending order of importance, so a narrow line sheds the first ones.
pub(super) fn session_facts(
	composer: &Composer,
	status: &StatusSnapshot<'_>,
	tabs: Option<TabSummary>,
) -> Vec<Span<'static>> {
	let muted = Style::default().fg(TEXT_MUTED);

	let effective_cost = status.session_cost + status.live_turn_cost();
	let near_cap = status
		.max_session_cost_usd
		.is_some_and(|cap| cap > 0.0 && effective_cost / cap >= 0.8);
	let mut spend_style = Style::default().fg(if near_cap { ACCENT_WARN } else { ACCENT_OK });
	if near_cap {
		spend_style = spend_style.add_modifier(Modifier::BOLD);
	}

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
		facts.push(warn(format!("▲ {} unverified", status.unverified_files)));
	}
	facts.push(Span::styled(status.verbosity.label(), muted));
	facts.push(Span::styled(short_model(status.model).to_string(), muted));
	if status.session_tokens > 0 {
		facts.push(Span::styled(
			format!("{} tok", format_tokens(status.session_tokens)),
			muted,
		));
	}
	let spend = spend_label(
		effective_cost,
		status.max_session_cost_usd,
		status.session_unpriced,
	);
	if !spend.is_empty() {
		facts.push(Span::styled(spend, spend_style));
	}
	facts
}

/// Keep the longest suffix of `facts` that fits `width` on its own, and lay it out with the
/// two columns that separate one fact from the next.
pub(super) fn fit_facts(facts: Vec<Span<'static>>, width: u16) -> Vec<Span<'static>> {
	let dim = Style::default().fg(TEXT_DIM);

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
	right
}
