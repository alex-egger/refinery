//! Comment- and string-aware lexical scanning: balanced top-level items and active-code
//! byte positions for span math.

use crate::loop_v1::tools::outline::{is_ident_byte, rust_code_byte_ranges};

// ── lexical scanner ───────────────────────────────────────────────────────────

/// A lexically scanned top-level item with its exact source byte span.
///
/// Spans start at the first active-code byte (outer attributes included, comments
/// excluded) and end just past the terminating `;` or `}`.
#[derive(Debug, Clone)]
pub(super) struct ScanItem {
	pub(super) start: usize,
	pub(super) end: usize,
	/// Outermost brace pair inside the item (fn/mod/impl/enum body), if any.
	pub(super) braces: Option<(usize, usize)>,
	/// Item terminated by `;` (rather than a brace).
	pub(super) semi: bool,
}

/// Scan the balanced top-level items of `text`, skipping comments, strings, char
/// literals, and leading inner attributes (`#![...]`). Offsets are byte positions into
/// `text` and are UTF-8 char boundaries by construction.
pub(super) fn scan_items(text: &str) -> Vec<ScanItem> {
	let lex = Lex::new(text);
	let bytes = text.as_bytes();
	let scan_from = lex.after_inner_attrs(0);

	let mut items: Vec<ScanItem> = Vec::new();
	let mut start: Option<usize> = None;
	let mut depth = 0usize;
	let mut open_brace: Option<usize> = None;
	let mut close_brace: Option<usize> = None;

	for &(rlo, rhi) in &lex.ranges {
		let mut p = rlo.max(scan_from);
		while p < rhi {
			match bytes[p] {
				b'{' => {
					start.get_or_insert(p);
					if depth == 0 && open_brace.is_none() {
						open_brace = Some(p);
					}
					depth += 1;
				}
				b'}' => {
					start.get_or_insert(p);
					if depth > 0 {
						depth -= 1;
						if depth == 0 && open_brace.is_some() && close_brace.is_none() {
							close_brace = Some(p);
						}
					}
					if depth == 0 {
						items.push(ScanItem {
							start: start.take().unwrap_or(p),
							end: p + 1,
							braces: open_brace.zip(close_brace),
							semi: false,
						});
						open_brace = None;
						close_brace = None;
					}
				}
				b';' if depth == 0 => {
					items.push(ScanItem {
						start: start.take().unwrap_or(p),
						end: p + 1,
						braces: open_brace.zip(close_brace),
						semi: true,
					});
					open_brace = None;
					close_brace = None;
				}
				_ => {
					start.get_or_insert(p);
				}
			}
			p += 1;
		}
	}
	merge_trailing_semis(items, bytes)
}

/// Merge a brace-terminated item directly followed by a lone `;` (e.g. `use a::{b};`,
/// `foo!{..};`) into a single `;`-terminated item so spans stay whole.
fn merge_trailing_semis(mut items: Vec<ScanItem>, bytes: &[u8]) -> Vec<ScanItem> {
	let mut merged: Vec<ScanItem> = Vec::with_capacity(items.len());
	for it in items.drain(..) {
		if let Some(last) = merged.last_mut()
			&& !last.semi
			&& last.braces.is_some()
			&& it.end == it.start + 1
			&& bytes[it.start] == b';'
		{
			last.end = it.end;
			last.semi = true;
			continue;
		}
		merged.push(it);
	}
	merged
}

/// Comment- and string-aware code-position helpers over one text slice.
pub(super) struct Lex<'a> {
	text: &'a str,
	ranges: Vec<(usize, usize)>,
}

impl<'a> Lex<'a> {
	pub(super) fn new(text: &'a str) -> Self {
		Self {
			text,
			ranges: rust_code_byte_ranges(text),
		}
	}

	/// First active-code byte at/after `from` (None if only comments/whitespace follow).
	fn next(&self, from: usize) -> Option<usize> {
		for &(lo, hi) in &self.ranges {
			if hi <= from {
				continue;
			}
			let p = lo.max(from);
			if p < hi {
				return Some(p);
			}
		}
		None
	}

	/// Byte offset just past the matching closer for the opener at `open_pos`.
	fn balanced_close(&self, open_pos: usize, open: u8, close: u8) -> Option<usize> {
		let bytes = self.text.as_bytes();
		let mut depth = 1usize;
		let mut p = open_pos;
		loop {
			p = self.next(p + 1)?;
			match bytes[p] {
				b if b == open => depth += 1,
				b if b == close => {
					depth -= 1;
					if depth == 0 {
						return Some(p + 1);
					}
				}
				_ => {}
			}
		}
	}

	/// First active-code byte after any leading *inner* attributes (`#![...]`), which are
	/// file/block prefixes and never part of an item span.
	fn after_inner_attrs(&self, from: usize) -> usize {
		let bytes = self.text.as_bytes();
		let mut p = from;
		while let Some(q) = self.next(p) {
			if bytes[q] != b'#' {
				return q;
			}
			// Inner attribute: `#![...]` (outer `#[...]` attributes stay part of the item).
			let Some(bang) = self.next(q + 1).filter(|&r| bytes[r] == b'!') else {
				return q;
			};
			let Some(open) = self.next(bang + 1).filter(|&s| bytes[s] == b'[') else {
				return q;
			};
			let Some(end) = self.balanced_close(open, b'[', b']') else {
				return q;
			};
			p = end;
		}
		p
	}

	/// First active-code byte after any leading outer attributes (`#[...]`).
	pub(super) fn after_attrs(&self, from: usize) -> usize {
		let bytes = self.text.as_bytes();
		let mut p = from;
		loop {
			let Some(q) = self.next(p) else {
				return p;
			};
			if bytes[q] != b'#' {
				return q;
			}
			// `#[...]` (or `#![...]`) attribute group.
			let open = match self.next(q + 1) {
				Some(r) if bytes[r] == b'[' => r,
				Some(r) if bytes[r] == b'!' => match self.next(r + 1) {
					Some(s) if bytes[s] == b'[' => s,
					_ => return q,
				},
				_ => return q,
			};
			let Some(end) = self.balanced_close(open, b'[', b']') else {
				return q;
			};
			p = end;
		}
	}

	/// Source span of a leading `pub`/`pub(...)` visibility at/after `from`.
	pub(super) fn vis_span(&self, from: usize) -> Option<(usize, usize)> {
		let bytes = self.text.as_bytes();
		let p = self.next(from)?;
		if !self.text[p..].starts_with("pub") {
			return None;
		}
		let end = p + 3;
		if is_ident_byte(*bytes.get(end).unwrap_or(&b' ')) {
			return None;
		}
		if let Some(q) = self.next(end)
			&& bytes[q] == b'('
			&& let Some(close) = self.balanced_close(q, b'(', b')')
		{
			return Some((p, close));
		}
		Some((p, end))
	}
}
