//! One pass over a file's lines: where the scanner stands inside strings and comments, how
//! deep the braces and parens are, which declarations are still waiting for their body to end,
//! and the import block being accumulated.

use super::{
	ImportBlockSpan, OutlineItem, detect_declaration_signature, find_leading_preamble,
	has_keyword_head, strip_line_comment,
};
use crate::outline::lexer::{try_parse_raw_string_start, try_skip_char_literal};

/// A declaration whose end line is not known yet: it closes at the brace or the semicolon that
/// matches the depth it was opened at.
#[derive(Debug)]
struct PendingDecl {
	item_idx: usize,
	depth: usize,
	opened_brace: bool,
}

/// Everything one pass over a file's bytes has to remember between lines.
pub(super) struct Scan {
	items: Vec<OutlineItem>,
	pending: Vec<PendingDecl>,
	import_start: Option<usize>,
	import_end: usize,
	import_count: usize,
	in_import_stmt: bool,
	imports_sealed: bool,
	brace_depth: usize,
	paren_depth: usize,
	block_comment_depth: usize,
	in_string: bool,
	raw_string_hashes: Option<usize>,
}

impl Scan {
	pub(super) fn new() -> Self {
		Self {
			items: Vec::new(),
			pending: Vec::new(),
			import_start: None,
			import_end: 0,
			import_count: 0,
			in_import_stmt: false,
			imports_sealed: false,
			brace_depth: 0,
			paren_depth: 0,
			block_comment_depth: 0,
			in_string: false,
			raw_string_hashes: None,
		}
	}

	/// Whether a line can start a statement at all: not inside a block comment, a string or a raw
	/// string, and not inside a parenthesised argument list.
	pub(super) fn at_statement_start(&self) -> bool {
		self.block_comment_depth == 0
			&& !self.in_string
			&& self.raw_string_hashes.is_none()
			&& self.paren_depth == 0
	}

	/// Whether the innermost open declaration is still waiting for the brace that starts its body.
	fn waiting_for_open(&self) -> bool {
		self.pending
			.last()
			.is_some_and(|p| !p.opened_brace && p.depth == self.brace_depth)
	}

	/// Accumulate the leading `use` statements into one span, and seal the block for good at the
	/// first line that is neither an import nor a comment.
	pub(super) fn track_imports(&mut self, line: &str, line_no: usize) {
		if self.imports_sealed || self.brace_depth != 0 {
			return;
		}
		let trimmed = strip_line_comment(line).trim();
		if self.in_import_stmt {
			self.import_end = line_no;
			if trimmed.ends_with(';') {
				self.in_import_stmt = false;
			}
		} else if has_keyword_head(trimmed, "use") {
			self.import_start.get_or_insert(line_no);
			self.import_end = line_no;
			self.import_count += 1;
			if !trimmed.ends_with(';') {
				self.in_import_stmt = true;
			}
		} else if !trimmed.is_empty()
			&& !trimmed.starts_with("//")
			&& !trimmed.starts_with("#![")
			&& self.import_start.is_some()
		{
			self.imports_sealed = true;
		}
	}

	/// Open a declaration when this line looks like one, there is room for it at this depth, and
	/// nothing is already waiting for its brace.
	pub(super) fn open_declaration(
		&mut self,
		lines: &[&str],
		idx: usize,
		line_no: usize,
		max_depth: usize,
	) {
		if self.brace_depth >= max_depth || self.waiting_for_open() {
			return;
		}
		let Some(sig) = detect_declaration_signature(lines[idx]) else {
			return;
		};
		if self.brace_depth == 0 && !sig.starts_with("pub use") {
			self.imports_sealed = true;
		}
		let (full_start_line, attr_start_line) = find_leading_preamble(lines, idx);
		let item_idx = self.items.len();
		self.items.push(OutlineItem {
			full_start_line,
			attr_start_line,
			start_line: line_no,
			end_line: line_no,
			depth: self.brace_depth,
			signature: sig,
		});
		self.pending.push(PendingDecl {
			item_idx,
			depth: self.brace_depth,
			opened_brace: false,
		});
	}

	/// End every pending declaration whose body closes at the current brace depth.
	fn close_braced(&mut self, line_no: usize) {
		while self
			.pending
			.last()
			.is_some_and(|top| top.opened_brace && top.depth == self.brace_depth)
		{
			// `last()` answered, so `pop()` has one to give.
			let Some(finished) = self.pending.pop() else {
				break;
			};
			self.items[finished.item_idx].end_line = line_no;
		}
	}

	/// End the pending declaration this semicolon terminates, if one is waiting for it.
	fn close_semicolon(&mut self, line_no: usize) {
		if self
			.pending
			.last()
			.is_some_and(|top| !top.opened_brace && top.depth == self.brace_depth)
			&& let Some(finished) = self.pending.pop()
		{
			self.items[finished.item_idx].end_line = line_no;
		}
	}

	/// Walk one line's bytes, moving every counter and closing whatever declarations end on it.
	pub(super) fn scan_line(&mut self, line: &str, line_no: usize) {
		let bytes = line.as_bytes();
		let mut i = 0;
		while i < bytes.len() {
			if let Some(hashes) = self.raw_string_hashes {
				if bytes[i] == b'"'
					&& i + hashes < bytes.len()
					&& bytes[i + 1..=i + hashes].iter().all(|&b| b == b'#')
				{
					self.raw_string_hashes = None;
					i += hashes + 1;
				} else {
					i += 1;
				}
				continue;
			}

			if self.in_string {
				if bytes[i] == b'\\' {
					i = (i + 2).min(bytes.len());
				} else if bytes[i] == b'"' {
					self.in_string = false;
					i += 1;
				} else {
					i += 1;
				}
				continue;
			}

			if self.block_comment_depth > 0 {
				if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
					self.block_comment_depth += 1;
					i += 2;
				} else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
					self.block_comment_depth -= 1;
					i += 2;
				} else {
					i += 1;
				}
				continue;
			}

			if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
				break;
			}
			if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
				self.block_comment_depth += 1;
				i += 2;
				continue;
			}

			if let Some((advance, hashes)) = try_parse_raw_string_start(bytes, i) {
				self.raw_string_hashes = Some(hashes);
				i += advance;
				continue;
			}

			if bytes[i] == b'"' {
				self.in_string = true;
				i += 1;
				continue;
			}

			if bytes[i] == b'\'' {
				if let Some(advance) = try_skip_char_literal(&line[i..]) {
					i += advance;
				} else {
					i += 1;
				}
				continue;
			}

			match bytes[i] {
				b'(' | b'[' => {
					self.paren_depth += 1;
				}
				b')' | b']' => {
					self.paren_depth = self.paren_depth.saturating_sub(1);
				}
				b'{' => {
					if let Some(top) = self.pending.last_mut()
						&& !top.opened_brace
						&& top.depth == self.brace_depth
					{
						top.opened_brace = true;
					}
					self.brace_depth += 1;
				}
				b'}' => {
					self.brace_depth = self.brace_depth.saturating_sub(1);
					if self.in_import_stmt && self.brace_depth == 0 {
						self.import_end = line_no;
					}
					self.close_braced(line_no);
				}
				b';' if self.paren_depth == 0 => {
					if self.in_import_stmt && self.brace_depth == 0 {
						self.import_end = line_no;
						self.in_import_stmt = false;
					}
					self.close_semicolon(line_no);
				}
				_ => {}
			}

			i += 1;
		}
	}

	/// The import block, when the file had one, and every declaration that was found.
	pub(super) fn finish(self) -> (Option<ImportBlockSpan>, Vec<OutlineItem>) {
		let imports = self.import_start.map(|start_line| ImportBlockSpan {
			start_line,
			end_line: self.import_end.max(start_line),
			count: self.import_count,
		});
		(imports, self.items)
	}
}
