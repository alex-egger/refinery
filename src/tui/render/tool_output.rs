//! Structured JSON and plain-text tool result syntax highlighting (`LINE#HASH` anchors, diagnostics).
//!
//! Tool output sits one shade behind the conversation: keys and anchors are dim, values a
//! little under body text, and colour only marks errors, warnings, and pass/fail status.

use ratatui::{
	style::Style,
	text::{Line, Span},
};
use serde_json::Value;

use crate::tui::cards::{body, dim, dim_bold, dim_italic, err_bold, warn};
use crate::tui::theme::{ACCENT_ERR, ACCENT_OK, TEXT_DIM};

use super::sanitize_text;

/// Format tool result items into syntax-highlighted multi-line `Line<'static>`s.
pub fn format_tool_result_lines(
	contents: &[rig::message::ToolResultContent],
) -> Vec<Line<'static>> {
	let mut lines = Vec::new();
	for item in contents {
		match item {
			rig::message::ToolResultContent::Text(t) => {
				let clean = sanitize_text(&t.text);
				if let Ok(val) = serde_json::from_str::<Value>(clean.trim()) {
					format_json_value(&val, 0, &mut lines);
				} else {
					for l in clean.split('\n') {
						lines.push(style_multiline_line("", l));
					}
				}
			}
			rig::message::ToolResultContent::Json { value } => {
				format_json_value(value, 0, &mut lines);
			}
			rig::message::ToolResultContent::Image(_) => {
				lines.push(Line::from(dim("[image attachment]")));
			}
		}
	}
	if lines.is_empty() {
		lines.push(Line::from(dim("(empty output)")));
	}
	lines
}

/// Human-friendly verbose JSON formatter that expands multi-line string values
/// into real indented lines instead of escaped `\n` blobs.
pub(crate) fn format_json_value(val: &Value, indent: usize, out: &mut Vec<Line<'static>>) {
	let pad = "  ".repeat(indent);
	let key = Style::default().fg(TEXT_DIM);
	match val {
		Value::Object(map) => {
			if map.is_empty() {
				out.push(Line::from(dim(format!("{pad}{{}}"))));
				return;
			}
			for (k, v) in map {
				match v {
					Value::String(s) if s.contains('\n') => {
						out.push(Line::from(vec![
							Span::raw(pad.clone()),
							Span::styled(format!("{k}: "), key),
							dim("│"),
						]));
						let block_pad = "  ".repeat(indent + 1);
						for line in sanitize_text(s).split('\n') {
							out.push(style_multiline_line(&block_pad, line));
						}
					}
					Value::String(s) if s.is_empty() => {
						out.push(Line::from(vec![
							Span::raw(pad.clone()),
							Span::styled(format!("{k}: "), key),
							dim("\"\""),
						]));
					}
					Value::Object(inner) if !inner.is_empty() => {
						out.push(Line::from(vec![
							Span::raw(pad.clone()),
							Span::styled(format!("{k}:"), key),
						]));
						format_json_value(v, indent + 1, out);
					}
					Value::Array(arr)
						if !arr.is_empty()
							&& arr.iter().any(|el| el.is_object() || el.is_array()) =>
					{
						out.push(Line::from(vec![
							Span::raw(pad.clone()),
							dim(format!("{k}: [{} items]", arr.len())),
						]));
						for (idx, el) in arr.iter().enumerate() {
							out.push(Line::from(vec![
								Span::raw("  ".repeat(indent + 1)),
								dim(format!("- #{idx}")),
							]));
							format_json_value(el, indent + 2, out);
						}
					}
					_ => {
						let mut spans =
							vec![Span::raw(pad.clone()), Span::styled(format!("{k}: "), key)];
						spans.extend(inline_value_spans(v));
						out.push(Line::from(spans));
					}
				}
			}
		}
		Value::Array(arr) => {
			if arr.is_empty() {
				out.push(Line::from(dim(format!("{pad}[]"))));
				return;
			}
			for el in arr {
				if el.is_object() || el.is_array() {
					format_json_value(el, indent + 1, out);
				} else {
					let mut spans = vec![Span::raw(pad.clone()), dim("- ")];
					spans.extend(inline_value_spans(el));
					out.push(Line::from(spans));
				}
			}
		}
		Value::String(s) if s.contains('\n') => {
			for line in sanitize_text(s).split('\n') {
				out.push(style_multiline_line(&pad, line));
			}
		}
		other => {
			let mut spans = vec![Span::raw(pad)];
			spans.extend(inline_value_spans(other));
			out.push(Line::from(spans));
		}
	}
}

/// Highlight plain-text tool envelopes, `LINE#HASH|code` anchors, and `[#[attr] ...]` tags.
fn style_multiline_line(pad: &str, line: &str) -> Line<'static> {
	let trimmed = line.trim();

	if trimmed == "..."
		|| trimmed == "--"
		|| trimmed == "--- stdout ---"
		|| trimmed == "--- stderr ---"
		|| trimmed == "--- panic anchors ---"
	{
		let mut spans = Vec::with_capacity(2);
		if !pad.is_empty() {
			spans.push(Span::raw(pad.to_string()));
		}
		spans.push(dim_italic(line.to_string()));
		return Line::from(spans);
	}

	if pad.is_empty()
		&& let Some((head, rest)) = line.split_once(": ")
		&& matches!(
			head,
			"file"
				| "dir"
				| "grep"
				| "patched"
				| "appended"
				| "wrote"
				| "moved"
				| "created directory"
				| "deleted file"
				| "deleted directory"
				| "refactor_rename"
				| "cargo check"
				| "cargo test"
				| "cargo fmt"
				| "cargo clippy"
				| "cargo verify"
		) {
		let status_color = if rest.starts_with("failed") {
			ACCENT_ERR
		} else if rest.starts_with("ok") || rest.starts_with("passed") {
			ACCENT_OK
		} else {
			TEXT_DIM
		};
		return Line::from(vec![
			dim_bold(format!("{head}: ")),
			Span::styled(rest.to_string(), Style::default().fg(status_color)),
		]);
	}

	// Tools print `✗ error` and `⚠ warning`; the transcript uses glyphs every font has.
	if trimmed.starts_with("✗ error") {
		return Line::from(vec![
			Span::raw(pad.to_string()),
			err_bold(line.replacen("✗", "×", 1)),
		]);
	}
	if trimmed.starts_with("⚠ warning") {
		return Line::from(vec![
			Span::raw(pad.to_string()),
			warn(line.replacen("⚠", "▲", 1)),
		]);
	}
	if trimmed.starts_with("[verify:") {
		return Line::from(vec![Span::raw(pad.to_string()), warn(line.to_string())]);
	}
	if trimmed.starts_with("--> ") {
		return Line::from(vec![Span::raw(pad.to_string()), body(line.to_string())]);
	}

	if let Some((prefix, rest)) = line.split_once('|')
		&& prefix.contains('#')
		&& prefix.len() <= 80
		&& prefix.bytes().any(|b| b.is_ascii_digit())
	{
		let mut spans = Vec::with_capacity(5);
		if !pad.is_empty() {
			spans.push(Span::raw(pad.to_string()));
		}
		spans.push(dim(prefix.to_string()));
		spans.push(dim("│"));

		if let Some((sig_part, attr_part)) = rest.rsplit_once("  [#[attr] ") {
			spans.push(body(sig_part.to_string()));
			spans.push(dim(format!("  [#[attr] {attr_part}")));
		} else {
			spans.push(body(rest.to_string()));
		}
		return Line::from(spans);
	}

	if let Some((hash_pos, _)) = line.match_indices('#').next()
		&& hash_pos > 0
		&& hash_pos < 80
		&& let Some(colon_rel) = line[hash_pos..].find(':')
		&& colon_rel <= 4
	{
		let split_at = hash_pos + colon_rel;
		let prefix = &line[..split_at];
		let rest = &line[split_at + 1..];
		if prefix.bytes().any(|b| b.is_ascii_digit()) {
			let mut spans = Vec::with_capacity(4);
			if !pad.is_empty() {
				spans.push(Span::raw(pad.to_string()));
			}
			spans.push(dim(prefix.to_string()));
			spans.push(dim("┊"));
			spans.push(body(rest.to_string()));
			return Line::from(spans);
		}
	}

	let mut spans = Vec::with_capacity(2);
	if !pad.is_empty() {
		spans.push(Span::raw(pad.to_string()));
	}
	spans.push(body(line.to_string()));
	Line::from(spans)
}

fn inline_value_spans(val: &Value) -> Vec<Span<'static>> {
	match val {
		Value::Null => vec![dim("null")],
		Value::String(s) => vec![body(format!("\"{}\"", sanitize_text(s)))],
		Value::Array(arr) => vec![body(format!(
			"[{}]",
			arr.iter()
				.map(Value::to_string)
				.collect::<Vec<_>>()
				.join(", ")
		))],
		other => vec![body(other.to_string())],
	}
}

/// Strings inside an array are cut this short so a batch of subtasks still reads as a batch.
const ARRAY_STRING_CAP: usize = 28;

/// Array items shown before `… +N` takes over.
const ARRAY_SHOWN: usize = 4;

/// One line of `key: value, …` for a tool call's arguments, at most `max_chars` wide. A string
/// keeps only its first line; an array is shown item by item, with short strings.
pub(crate) fn compact_json_summary(val: &Value, max_chars: usize) -> String {
	fn quoted(s: &str, cap: usize) -> String {
		let first = s.lines().next().unwrap_or_default();
		let mut chars = first.chars();
		let kept: String = chars.by_ref().take(cap).collect();
		if s.contains('\n') || chars.next().is_some() {
			format!("\"{kept}…\"")
		} else {
			format!("\"{kept}\"")
		}
	}

	fn render(val: &Value, string_cap: usize) -> String {
		match val {
			Value::String(s) => quoted(s, string_cap),
			Value::Object(map) => map
				.iter()
				.map(|(k, v)| format!("{k}: {}", render(v, string_cap)))
				.collect::<Vec<_>>()
				.join(", "),
			Value::Array(items) => {
				let inner_cap = string_cap.min(ARRAY_STRING_CAP);
				let shown: Vec<String> = items
					.iter()
					.take(ARRAY_SHOWN)
					.map(|item| match item {
						Value::Object(_) => format!("{{{}}}", render(item, inner_cap)),
						other => render(other, inner_cap),
					})
					.collect();
				let rest = match items.len().checked_sub(ARRAY_SHOWN) {
					Some(0) | None => String::new(),
					Some(n) => format!(", … +{n}"),
				};
				format!("[{}{rest}]", shown.join(", "))
			}
			other => other.to_string(),
		}
	}

	let clean = sanitize_text(&render(val, max_chars));
	match clean.char_indices().nth(max_chars) {
		Some((idx, _)) => format!("{}…", &clean[..idx]),
		None => clean,
	}
}

#[cfg(test)]
mod tests;
