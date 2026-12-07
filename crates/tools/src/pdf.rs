//! Bounded local PDF text extraction and simple text-document generation.

use std::{collections::BTreeSet, path::PathBuf};

use printpdf::{BuiltinFont, Mm, PdfDocument};
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::workspace::{
	atomic_write_file, display_relative, resolve_workspace_path, resolve_workspace_write_path,
};

const DEFAULT_MAX_CHARS: usize = 24_000;
const MAX_CHARS: usize = 60_000;
const MAX_PDF_BYTES: u64 = 16 * 1024 * 1024;
const MAX_WRITE_CHARS: usize = 512 * 1024;
const LINES_PER_PAGE: usize = 48;
const WRAP_COLUMNS: usize = 95;

#[derive(Debug, Clone, Deserialize)]
pub struct PdfReadArgs {
	pub file: String,
	/// Optional 1-based pages/ranges, for example `1-3,7`.
	#[serde(default)]
	pub pages: Option<String>,
	#[serde(default)]
	pub max_chars: Option<usize>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PdfWriteArgs {
	pub file: String,
	pub content: String,
	#[serde(default)]
	pub title: Option<String>,
}

pub struct PdfRead;
pub struct PdfWrite;

impl Tool for PdfRead {
	const NAME: &'static str = "pdf_read";
	type Error = ToolExecutionError;
	type Args = PdfReadArgs;
	type Output = String;

	fn description(&self) -> String {
		"Extract bounded text from selected pages of a local workspace PDF.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["file"],"properties":{
			"file":{"type":"string","description":"Workspace-relative PDF path"},
			"pages":{"type":"string","description":"Optional 1-based pages/ranges: 1-3,7"},
			"max_chars":{"type":"integer","description":"Output cap (default 24000, max 60000)"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		pdf_read_exec(args)
	}
}

impl Tool for PdfWrite {
	const NAME: &'static str = "pdf_write";
	type Error = ToolExecutionError;
	type Args = PdfWriteArgs;
	type Output = String;

	fn description(&self) -> String {
		"Write wrapped text as a paginated A4 PDF in the workspace (atomic replace)."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["file","content"],"properties":{
			"file":{"type":"string","description":"Workspace-relative output ending in .pdf"},
			"content":{"type":"string","description":"Text to paginate and write"},
			"title":{"type":"string","description":"Optional document title"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		pdf_write_exec(args)
	}
}

pub(super) fn pdf_read_exec(args: PdfReadArgs) -> Result<String, ToolExecutionError> {
	let path = checked_pdf_path(&args.file, false)?;
	let metadata = std::fs::metadata(&path).map_err(|e| {
		ToolExecutionError::other(format!("cannot inspect '{}': {e}", display_relative(&path)))
	})?;
	if metadata.len() > MAX_PDF_BYTES {
		return Err(ToolExecutionError::other(format!(
			"PDF is {} bytes; the limit is {MAX_PDF_BYTES}",
			metadata.len()
		)));
	}
	let bytes = std::fs::read(&path).map_err(|e| {
		ToolExecutionError::other(format!("cannot read '{}': {e}", display_relative(&path)))
	})?;
	let extracted = pdf_extract::extract_text_from_mem_by_pages(&bytes)
		.map_err(|e| ToolExecutionError::other(format!("PDF extraction failed: {e}")))?;
	let selected = parse_pages(args.pages.as_deref(), extracted.len())?;
	let max_chars = args
		.max_chars
		.unwrap_or(DEFAULT_MAX_CHARS)
		.clamp(1, MAX_CHARS);
	let mut text = String::new();
	for page in &selected {
		let page_text = extracted
			.get(page - 1)
			.map(String::as_str)
			.unwrap_or_default();
		text.push_str(&format!("\n\n--- Page {page} ---\n"));
		text.push_str(page_text.trim());
	}
	let (text, truncated) = truncate_chars(text.trim().to_string(), max_chars);
	let mut output = format!(
		"pdf_read: {} pages={} selected={} chars={}{}\n{}",
		display_relative(&path),
		extracted.len(),
		selected.len(),
		text.chars().count(),
		if truncated { " truncated=true" } else { "" },
		text
	);
	if text.is_empty() {
		output.push_str("\n[No extractable text; scanned/image-only PDFs require OCR.]");
	}
	Ok(output)
}

pub(super) fn pdf_write_exec(args: PdfWriteArgs) -> Result<String, ToolExecutionError> {
	if args.content.chars().count() > MAX_WRITE_CHARS {
		return Err(ToolExecutionError::other(format!(
			"content exceeds the {MAX_WRITE_CHARS}-character limit"
		)));
	}
	if args.content.trim().is_empty() {
		return Err(ToolExecutionError::other("content must not be empty"));
	}
	let path = checked_pdf_path(&args.file, true)?;
	let title = args.title.as_deref().unwrap_or("Document");
	let (bytes, pages, replacements) = render_text_pdf(&args.content, title)?;
	atomic_write_file(&path, &bytes)?;
	Ok(format!(
		"pdf_write: wrote {} ({} bytes, {pages} page(s), {replacements} unsupported-character replacement(s))",
		display_relative(&path),
		bytes.len()
	))
}

fn checked_pdf_path(file: &str, write: bool) -> Result<PathBuf, ToolExecutionError> {
	if !file.to_ascii_lowercase().ends_with(".pdf") {
		return Err(ToolExecutionError::other("PDF path must end in `.pdf`"));
	}
	if write {
		resolve_workspace_write_path(file)
	} else {
		resolve_workspace_path(file)
	}
}

fn parse_pages(
	raw: Option<&str>,
	page_count: usize,
) -> Result<Vec<usize>, ToolExecutionError> {
	if page_count == 0 {
		return Err(ToolExecutionError::other("PDF has no pages"));
	}
	let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
		return Ok((1..=page_count).collect());
	};
	let mut pages = BTreeSet::new();
	for part in raw.split(',') {
		let part = part.trim();
		if part.is_empty() {
			return Err(ToolExecutionError::other("empty page selector"));
		}
		let (start, end) = if let Some((a, b)) = part.split_once('-') {
			(parse_page(a)?, parse_page(b)?)
		} else {
			let page = parse_page(part)?;
			(page, page)
		};
		if start == 0 || end < start || end > page_count {
			return Err(ToolExecutionError::other(format!(
				"invalid page range '{part}' for a {page_count}-page PDF"
			)));
		}
		pages.extend(start..=end);
		if pages.len() > 500 {
			return Err(ToolExecutionError::other(
				"select at most 500 pages per call",
			));
		}
	}
	Ok(pages.into_iter().collect())
}

fn parse_page(raw: &str) -> Result<usize, ToolExecutionError> {
	raw.trim()
		.parse::<usize>()
		.map_err(|_| ToolExecutionError::other(format!("invalid page number '{raw}'")))
}

fn truncate_chars(text: String, max: usize) -> (String, bool) {
	if text.chars().count() <= max {
		return (text, false);
	}
	let mut output: String = text.chars().take(max).collect();
	output.push_str("\n\n[...truncated; use pages or max_chars to read more]");
	(output, true)
}

pub(super) fn render_text_pdf(
	content: &str,
	title: &str,
) -> Result<(Vec<u8>, usize, usize), ToolExecutionError> {
	let (content, replacements) = builtin_font_text(content);
	let (title, _) = builtin_font_text(title);
	let mut lines = Vec::new();
	for source_line in content.lines() {
		wrap_line(source_line, WRAP_COLUMNS, &mut lines);
	}
	if lines.is_empty() {
		lines.push(String::new());
	}
	let page_lines: Vec<&[String]> = lines.chunks(LINES_PER_PAGE).collect();
	let page_count = page_lines.len();
	let (doc, first_page, first_layer) =
		PdfDocument::new(&title, Mm(210.0), Mm(297.0), "Text");
	let font = doc
		.add_builtin_font(BuiltinFont::Helvetica)
		.map_err(|e| ToolExecutionError::other(format!("cannot initialize PDF font: {e}")))?;
	for (index, page) in page_lines.iter().enumerate() {
		let (page_id, layer_id) = if index == 0 {
			(first_page, first_layer)
		} else {
			doc.add_page(Mm(210.0), Mm(297.0), "Text")
		};
		let layer = doc.get_page(page_id).get_layer(layer_id);
		layer.begin_text_section();
		layer.set_font(&font, 10.0);
		layer.set_text_cursor(Mm(15.0), Mm(280.0));
		layer.set_line_height(14.0);
		for line in *page {
			layer.write_text(line, &font);
			layer.add_line_break();
		}
		layer.end_text_section();
	}
	let bytes = doc
		.save_to_bytes()
		.map_err(|e| ToolExecutionError::other(format!("cannot encode PDF: {e}")))?;
	Ok((bytes, page_count, replacements))
}

/// Built-in Helvetica supports Windows-1252. Transliterate common typography and replace the rest.
fn builtin_font_text(input: &str) -> (String, usize) {
	let mut output = String::with_capacity(input.len());
	let mut replacements = 0;
	for ch in input.chars() {
		let replacement = match ch {
			'‘' | '’' => Some("'"),
			'“' | '”' => Some("\""),
			'–' | '—' | '−' => Some("-"),
			'…' => Some("..."),
			'\u{00a0}' => Some(" "),
			_ => None,
		};
		if let Some(replacement) = replacement {
			output.push_str(replacement);
			replacements += 1;
		} else if ch == '\n' || ch == '\t' || ch == '\r' || (ch as u32) <= 0xff {
			output.push(ch);
		} else {
			output.push('?');
			replacements += 1;
		}
	}
	(output, replacements)
}

fn wrap_line(line: &str, width: usize, output: &mut Vec<String>) {
	if line.is_empty() {
		output.push(String::new());
		return;
	}
	let mut current = String::new();
	for word in line.split_whitespace() {
		let mut remaining = word;
		while remaining.chars().count() > width {
			if !current.is_empty() {
				output.push(std::mem::take(&mut current));
			}
			let split = remaining
				.char_indices()
				.nth(width)
				.map(|(i, _)| i)
				.unwrap_or(remaining.len());
			output.push(remaining[..split].to_string());
			remaining = &remaining[split..];
		}
		let needed = remaining.chars().count() + usize::from(!current.is_empty());
		if current.chars().count() + needed > width && !current.is_empty() {
			output.push(std::mem::take(&mut current));
		}
		if !current.is_empty() {
			current.push(' ');
		}
		current.push_str(remaining);
	}
	if !current.is_empty() {
		output.push(current);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn page_selectors_are_checked() {
		assert_eq!(parse_pages(Some("1-3,5"), 5).unwrap(), vec![1, 2, 3, 5]);
		assert!(parse_pages(Some("0"), 5).is_err());
		assert!(parse_pages(Some("6"), 5).is_err());
		assert!(parse_pages(Some("3-2"), 5).is_err());
		assert!(parse_pages(Some("bad"), 5).is_err());
	}

	#[test]
	fn generated_pdf_round_trips_text_and_pages() {
		let input = format!("Hello PDF\n{}", "line\n".repeat(55));
		let (bytes, pages, replacements) = render_text_pdf(&input, "Round trip").unwrap();
		assert!(bytes.starts_with(b"%PDF"));
		assert_eq!(pages, 2);
		assert_eq!(replacements, 0);
		let extracted = pdf_extract::extract_text_from_mem_by_pages(&bytes).unwrap();
		assert_eq!(extracted.len(), 2);
		assert!(extracted[0].contains("Hello PDF"), "{}", extracted[0]);
	}

	#[test]
	fn unicode_fallback_is_counted_not_silently_dropped() {
		let (text, replacements) = builtin_font_text("a — b 😀");
		assert_eq!(text, "a - b ?");
		assert_eq!(replacements, 2);
	}

	#[test]
	fn wrapping_bounds_lines() {
		let mut lines = Vec::new();
		wrap_line(&"word ".repeat(100), 20, &mut lines);
		assert!(lines.len() > 1);
		assert!(lines.iter().all(|line| line.chars().count() <= 20));
	}
}
