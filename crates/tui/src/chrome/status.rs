//! The single status line under the input box, with its span-clipping helpers.
//!
//! Submodules:
//! - left: what the turn is doing, and the key hints that apply right now.
//! - facts: the session facts on the right, and the suffix of them that fits.

use ratatui::text::{Line, Span};

use refinery_base::accounting::unpriced_tag;

use crate::{
	composer::{Composer, VimMode},
	state::StatusSnapshot,
	workbench::TabSummary,
};

mod facts;
mod left;

use facts::{fit_facts, session_facts};
use left::activity_and_hints;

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
	let (mut left, groups) = activity_and_hints(composer, status, tick, hints, game_ruling);
	let right = fit_facts(session_facts(composer, status, tabs), width);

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

fn short_model(model: &str) -> &str {
	model.rsplit('/').next().unwrap_or(model)
}

/// The session's spend, with its cap when one is set, and the calls the dollars leave out as
/// ` +n`. Nothing is shown for a session that has spent nothing, priced everything, and has no
/// cap: the model on this machine never spends.
fn spend_label(cost: f64, cap: Option<f64>, unpriced: u64) -> String {
	if cost <= 0.0 && cap.is_none() && unpriced == 0 {
		return String::new();
	}
	let dollars = match cap {
		Some(cap) => format!("${cost:.4}/${cap:.2}"),
		None => format!("${cost:.4}"),
	};
	format!("{dollars}{}", unpriced_tag(unpriced))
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
mod tests;
