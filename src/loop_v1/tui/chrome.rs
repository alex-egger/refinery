//! Input box borders, queued-prompt rows, and the single status line under the input box.

use ratatui::{
	buffer::Cell,
	style::{Color, Modifier, Style},
	text::{Line, Span},
};

use crate::loop_v1::tools::approval::{ApprovalRequest, ApprovalSubject};
use crate::loop_v1::tools::permissions;

use super::{
	composer::{Composer, VimMode},
	render::sanitize_text,
	state::{SPINNER_FRAMES, StatusSnapshot, TurnUiState, format_duration},
	theme::{
		ACCENT_ERR, ACCENT_OK, ACCENT_WARN, BORDER_DIM, BRAND_CYAN, BRAND_VIOLET, TEXT_BODY,
		TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED, class_color, format_tokens,
	},
	workbench::{Tab, TabSummary},
};

/// Border colour for the input box: violet while a `:command` is being typed, dim otherwise.
/// The prompt marker alone carries the vim mode.
pub(crate) fn composer_border_color(mode: VimMode) -> Color {
	match mode {
		VimMode::Command => BRAND_VIOLET,
		_ => BORDER_DIM,
	}
}

/// Top rounded border of the input box.
pub(crate) fn build_composer_top_border(width: u16, border_col: Color) -> Line<'static> {
	let fill = "─".repeat(width.saturating_sub(2) as usize);
	Line::from(Span::styled(
		format!("╭{fill}╮"),
		Style::default().fg(border_col),
	))
}

/// Bottom rounded border of the input box.
pub(crate) fn build_composer_bottom_border(width: u16, border_col: Color) -> Line<'static> {
	let fill = "─".repeat(width.saturating_sub(2) as usize);
	Line::from(Span::styled(
		format!("╰{fill}╯"),
		Style::default().fg(border_col),
	))
}

/// Frame a single visual line of the input box inside `│ ... │` padded to exact `width`.
pub(crate) fn frame_composer_line(
	mut inner_spans: Vec<Span<'static>>,
	width: u16,
	border_col: Color,
) -> Line<'static> {
	let inner_w = width.saturating_sub(4) as usize;
	let border_style = Style::default().fg(border_col);

	let used: usize = inner_spans.iter().map(Span::width).sum();
	let mut out = Vec::with_capacity(inner_spans.len() + 3);
	out.push(Span::styled("│ ", border_style));
	out.append(&mut inner_spans);
	if used < inner_w {
		out.push(Span::raw(" ".repeat(inner_w - used)));
	}
	out.push(Span::styled(" │", border_style));
	Line::from(out)
}

/// Queued prompts as plain dim rows above the input box, at most three of them.
pub(crate) fn build_queued_prompt_lines(queued: &[String], width: u16) -> Vec<Line<'static>> {
	let dim = Style::default().fg(TEXT_DIM);
	let max_preview = usize::from(width.saturating_sub(16)).max(12);
	let mut lines = Vec::new();
	for (idx, prompt) in queued.iter().take(3).enumerate() {
		let clean = sanitize_text(prompt.trim());
		let single_line = clean.lines().next().unwrap_or("");
		let mut chars = single_line.chars();
		let preview: String = chars.by_ref().take(max_preview).collect();
		let ellipsis = if chars.next().is_some() { "…" } else { "" };
		lines.push(Line::from(vec![
			Span::styled("  ↳ ", dim),
			Span::styled(format!("{} queued ", idx + 1), dim),
			Span::styled(
				format!("\"{preview}{ellipsis}\""),
				Style::default().fg(TEXT_MUTED),
			),
		]));
	}
	if queued.len() > 3 {
		lines.push(Line::from(Span::styled(
			format!("  ↳ +{} more queued", queued.len() - 3),
			dim,
		)));
	}
	lines
}

/// A call waiting for the user's answer: what it is about to do, and the keys that answer.
///
/// A shell command shows its working directory and time limit, and its first lines when it is
/// long. Any other tool shows what its arguments say it is about, and takes "always" for an
/// answer, which a shell command never does.
pub(crate) fn build_approval_lines(
	request: &ApprovalRequest,
	width: u16,
) -> Vec<Line<'static>> {
	let bright = Style::default().fg(TEXT_BRIGHT);
	let dim = Style::default().fg(TEXT_DIM);
	let room = usize::from(width.saturating_sub(4)).max(16);
	// The start of a line, and whether more of it was left out.
	let cut = |row: &str| {
		let mut chars = row.chars();
		let text: String = chars.by_ref().take(room).collect();
		let ellipsis = if chars.next().is_some() { "…" } else { "" };
		(text, ellipsis)
	};
	let key = |color| Style::default().fg(color).add_modifier(Modifier::BOLD);
	let refuse = [
		Span::styled("n", key(ACCENT_ERR)),
		Span::styled(" or ", dim),
		Span::styled("esc", key(ACCENT_ERR)),
		Span::styled(" refuse", dim),
	];

	match &request.subject {
		ApprovalSubject::Shell {
			command,
			cwd,
			timeout_secs,
		} => {
			let label = Style::default()
				.fg(ACCENT_WARN)
				.add_modifier(Modifier::BOLD);
			let shown = 4;
			let clean = sanitize_text(command);
			let total = clean.lines().count();
			let mut lines = vec![Line::from(Span::styled("shell wants to run:", label))];
			for row in clean.lines().take(shown) {
				let (text, ellipsis) = cut(row);
				lines.push(Line::from(vec![
					Span::raw("  "),
					Span::styled(format!("{text}{ellipsis}"), bright),
				]));
			}
			if total > shown {
				lines.push(Line::from(Span::styled(
					format!("  … +{} more lines", total - shown),
					dim,
				)));
			}
			let mut line = vec![
				Span::styled("  in ", dim),
				Span::styled(cwd.clone(), Style::default().fg(TEXT_MUTED)),
				Span::styled(format!(" · up to {timeout_secs}s · "), dim),
				Span::styled("y", key(ACCENT_OK)),
				Span::styled(" run it · ", dim),
			];
			line.extend(refuse);
			lines.push(Line::from(line));
			lines
		}
		ApprovalSubject::Tool {
			name,
			class,
			summary,
		} => {
			let label = Style::default()
				.fg(class_color(*class))
				.add_modifier(Modifier::BOLD);
			let about = if summary.is_empty() {
				"(no arguments)".to_string()
			} else {
				summary.clone()
			};
			let mut line = vec![
				Span::styled("  y", key(ACCENT_OK)),
				Span::styled(" once · ", dim),
				Span::styled("a", key(ACCENT_OK)),
				Span::styled(format!(" always for {name} · "), dim),
			];
			line.extend(refuse);
			let mut lines = vec![Line::from(Span::styled(
				format!("{name} wants to {}:", permissions::verb(name, *class)),
				label,
			))];
			for row in wrap_rows(&about, room, SUMMARY_ROWS) {
				lines.push(Line::from(vec![Span::raw("  "), Span::styled(row, bright)]));
			}
			lines.push(Line::from(line));
			lines
		}
	}
}

/// How many rows a tool's summary may take, so a delegation shows each of its tasks.
const SUMMARY_ROWS: usize = 3;

/// `text` broken at its spaces into rows of at most `room` characters, at most `max` of them. A
/// word longer than a row is cut into pieces that fit; when more is left than rows, the last row
/// ends in an ellipsis.
fn wrap_rows(text: &str, room: usize, max: usize) -> Vec<String> {
	let pieces = text
		.split(' ')
		.filter(|word| !word.is_empty())
		.flat_map(|word| {
			let mut chars = word.chars();
			std::iter::from_fn(move || {
				let piece: String = chars.by_ref().take(room).collect();
				(!piece.is_empty()).then_some(piece)
			})
		});
	let mut rows: Vec<String> = Vec::new();
	let mut row = String::new();
	for piece in pieces {
		if !row.is_empty() && row.chars().count() + 1 + piece.chars().count() > room {
			rows.push(std::mem::take(&mut row));
			if rows.len() == max {
				let last = rows
					.last_mut()
					.unwrap_or_else(|| unreachable!("a row was just pushed"));
				last.pop();
				last.push('…');
				return rows;
			}
		}
		if !row.is_empty() {
			row.push(' ');
		}
		row.push_str(&piece);
	}
	if !row.is_empty() {
		rows.push(row);
	}
	rows
}

/// Build the one status line under the input box: what is happening (or which keys apply) on
/// the left when `hints` is set (the deck over the box carries them otherwise), session facts
/// on the right. When the line is too narrow, the facts on the right are kept and whole hints
/// are dropped from the left; if the facts alone do not fit, the least important fact goes first.
pub(crate) fn build_status_line(
	composer: &Composer,
	status: &StatusSnapshot<'_>,
	tabs: Option<TabSummary>,
	width: u16,
	tick: usize,
	hints: bool,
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
	let records = crate::loop_v1::tools::delegate::list_subagent_records();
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

fn clip_spans_to_width(spans: Vec<Span<'static>>, width: usize) -> Line<'static> {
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

/// The tabs on Ember's rule: one row of labels, each a tab's number and name and what is going on
/// in it, and the piece of the rule under the active one, lit.
pub(crate) struct TabLine {
	/// The labels, one row, no wider than the room there is for them.
	pub labels: Line<'static>,
	/// The column of the lit rule, counted from the first label's.
	pub lit_at: usize,
	/// The rule under the active tab.
	pub lit: Vec<Cell>,
}

/// Lay the tabs out in `width` columns. There is nothing to show with fewer than two tabs, and
/// when they do not all fit, the ones left out are the farthest from the active tab.
pub(crate) fn build_tab_line(tabs: &[Tab], active: usize, width: usize) -> Option<TabLine> {
	if tabs.len() < 2 || active >= tabs.len() || width < 12 {
		return None;
	}
	let labels: Vec<Vec<Span<'static>>> = tabs
		.iter()
		.enumerate()
		.map(|(idx, tab)| tab_label(idx + 1, tab, idx == active))
		.collect();
	let widths: Vec<usize> = labels
		.iter()
		.map(|spans| spans.iter().map(Span::width).sum())
		.collect();
	let all = widths.iter().sum::<usize>() + 2 * (tabs.len() - 1);
	let (first, last) = if all <= width {
		(0, tabs.len())
	} else {
		tab_window(&widths, active, width)
	};

	let mut spans = Vec::new();
	if first > 0 {
		spans.push(Span::styled("… ", Style::default().fg(TEXT_DIM)));
	}
	let mut lit_at = None;
	for (idx, label) in labels.iter().enumerate().take(last).skip(first) {
		if idx > first {
			spans.push(Span::raw("  "));
		}
		if idx == active {
			lit_at = Some(spans.iter().map(Span::width).sum());
		}
		spans.extend(label.iter().cloned());
	}
	if last < tabs.len() {
		spans.push(Span::styled(" …", Style::default().fg(TEXT_DIM)));
	}
	let lit_at = lit_at?;
	let lit_len = widths[active].min(width.saturating_sub(lit_at));
	Some(TabLine {
		labels: clip_spans_to_width(spans, width),
		lit_at,
		lit: vec![lit_rule_cell(); lit_len],
	})
}

/// One tab: its number, its name, and what is going on in it. The active one is the brightest
/// thing on the rule; the others are muted.
fn tab_label(place: usize, tab: &Tab, active: bool) -> Vec<Span<'static>> {
	let mut spans = vec![
		Span::styled(format!("{place} "), Style::default().fg(TEXT_DIM)),
		Span::styled(
			tab.title.clone(),
			Style::default().fg(if active { TEXT_BRIGHT } else { TEXT_MUTED }),
		),
	];
	if tab.running || tab.queued > 0 {
		spans.push(Span::styled(" ▶", Style::default().fg(BRAND_CYAN)));
	}
	if tab.unread > 0 {
		spans.push(Span::styled(
			format!(" +{}", tab.unread),
			Style::default().fg(if active { TEXT_BODY } else { TEXT_BRIGHT }),
		));
	}
	if tab.has_draft && !active {
		spans.push(Span::styled(" •", Style::default().fg(TEXT_DIM)));
	}
	spans
}

/// Which tabs to show when they do not all fit: the active one and as many around it as the room
/// holds, taken from either side in turn. An ellipsis stands for the rest on each side.
fn tab_window(widths: &[usize], active: usize, width: usize) -> (usize, usize) {
	let (mut first, mut last) = (active, active + 1);
	let mut prefer_left = false;
	loop {
		let fits = |first: usize, last: usize| {
			widths[first..last].iter().sum::<usize>()
				+ 2 * (last - first - 1)
				+ 2 * usize::from(first > 0)
				+ 2 * usize::from(last < widths.len())
				<= width
		};
		let left = first > 0 && fits(first - 1, last);
		let right = last < widths.len() && fits(first, last + 1);
		if left && (!right || prefer_left) {
			first -= 1;
			prefer_left = false;
		} else if right {
			last += 1;
			prefer_left = true;
		} else {
			return (first, last);
		}
	}
}

/// A piece of the rule under the active tab, lit.
fn lit_rule_cell() -> Cell {
	let mut cell = Cell::new("─");
	cell.set_fg(BRAND_CYAN);
	cell
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::{tools::permissions::PermissionClass, tui::state::Verbosity};

	fn read_request(summary: &str) -> ApprovalRequest {
		ApprovalRequest {
			id: 1,
			session_id: 1,

			since: std::time::Instant::now(),
			subject: ApprovalSubject::Tool {
				name: "read_file".into(),
				class: PermissionClass::Read,
				summary: summary.into(),
			},
		}
	}

	fn plain(lines: &[Line<'static>]) -> Vec<String> {
		lines
			.iter()
			.map(|line| {
				line.spans
					.iter()
					.map(|span| span.content.to_string())
					.collect()
			})
			.collect()
	}

	#[test]
	fn a_tool_prompt_says_what_the_call_is_about_and_how_to_answer() {
		let lines = build_approval_lines(&read_request("file src/main.rs · end_line 120"), 80);
		assert_eq!(
			plain(&lines),
			vec![
				"read_file wants to read:",
				"  file src/main.rs · end_line 120",
				"  y once · a always for read_file · n or esc refuse",
			]
		);
		assert_eq!(
			plain(&build_approval_lines(&read_request(""), 80))[1],
			"  (no arguments)"
		);
	}

	#[test]
	fn a_long_summary_wraps_at_spaces_and_says_when_more_was_left() {
		assert_eq!(wrap_rows("one two three", 20, 3), vec!["one two three"]);
		assert_eq!(
			wrap_rows("one two three four five six", 9, 3),
			vec!["one two", "three", "four fiv…"]
		);
		// A word longer than a row is cut into pieces that fit.
		let long = "x".repeat(25);
		assert_eq!(
			wrap_rows(&long, 10, 3),
			vec!["x".repeat(10), "x".repeat(10), "x".repeat(5)]
		);
		assert_eq!(wrap_rows("  ", 10, 3), Vec::<String>::new());
	}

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
			let status = build_status_line(&composer, &snapshot, None, width, 3, true);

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
		let wide = build_status_line(&composer, &snapshot, None, 120, 0, true).to_string();
		let narrow = build_status_line(&composer, &snapshot, None, 24, 0, true).to_string();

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
		let one = build_status_line(&composer, &snapshot, None, 120, 0, true).to_string();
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
		)
		.to_string();

		assert!(!one.contains("tabs"));
		assert!(two.contains("1/3 tabs"));
		assert!(two.contains("▶"));
	}

	#[test]
	fn tab_line_shows_every_tab_and_lights_the_active_one() {
		use super::super::workbench::{DEFAULT_SESSION_ID, Workbench};

		let mut wb = Workbench::new();
		assert!(
			build_tab_line(wb.tabs(), 0, 80).is_none(),
			"one tab is no line"
		);

		let second = wb.create_tab(Some("permissions".to_string())).unwrap();
		let third = wb.create_tab(Some("search".to_string())).unwrap();
		wb.set_running(second, true);
		for _ in 0..3 {
			wb.mark_unread(third);
		}
		wb.set_draft(third, true);
		wb.select(DEFAULT_SESSION_ID);
		let line = build_tab_line(wb.tabs(), wb.active_index(), 80).unwrap();
		assert_eq!(
			line.labels.to_string().trim_end(),
			"1 main  2 permissions ▶  3 search +3 •"
		);
		assert_eq!((line.lit_at, line.lit.len()), (0, "1 main".len()));
		assert_eq!(line.lit[0].symbol(), "─");
		assert_eq!(line.lit[0].fg, BRAND_CYAN);

		// Arriving on a tab reads it, and the draft there is the one being typed.
		wb.select(third);
		let line = build_tab_line(wb.tabs(), wb.active_index(), 80).unwrap();
		assert_eq!(
			line.labels.to_string().trim_end(),
			"1 main  2 permissions ▶  3 search"
		);
		assert_eq!((line.lit_at, line.lit.len()), (25, "3 search".len()));
	}

	#[test]
	fn tab_line_keeps_the_active_tab_when_they_do_not_all_fit() {
		use super::super::workbench::Workbench;

		let mut wb = Workbench::new();
		for idx in 0..6 {
			wb.create_tab(Some(format!("tab number {idx}"))).unwrap();
		}
		// 34 columns: the active tab, one after it, and an ellipsis on either side.
		wb.select(3);
		let line = build_tab_line(wb.tabs(), wb.active_index(), 34).unwrap();
		assert_eq!(
			line.labels.to_string().trim_end(),
			"… 3 tab number 1  4 tab number 2 …"
		);
		assert_eq!((line.lit_at, line.lit.len()), (2, 14));

		// At the start of the row there is nothing to stand in for on the left.
		wb.select(1);
		let line = build_tab_line(wb.tabs(), wb.active_index(), 34).unwrap();
		assert_eq!(
			line.labels.to_string().trim_end(),
			"1 main  2 tab number 0 …"
		);
		assert_eq!((line.lit_at, line.lit.len()), (0, 6));
	}

	#[test]
	fn queued_prompt_rows_are_plain_and_capped() {
		let queued: Vec<String> = (0..5).map(|i| format!("prompt {i}")).collect();
		let lines = build_queued_prompt_lines(&queued, 80);

		assert_eq!(lines.len(), 4);
		assert!(lines[3].to_string().contains("+2 more queued"));
		assert!(!lines.iter().any(|l| l.to_string().contains('\n')));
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
