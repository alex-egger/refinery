//! The call waiting for the user's answer, rendered as rows.

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use crate::loop_v1::tools::{
	approval::{ApprovalRequest, ApprovalSubject},
	permissions,
};
use crate::loop_v1::tui::{
	render::sanitize_text,
	theme::{
		ACCENT_ERR, ACCENT_OK, ACCENT_WARN, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED, class_color,
	},
};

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

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::permissions::PermissionClass;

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
}
