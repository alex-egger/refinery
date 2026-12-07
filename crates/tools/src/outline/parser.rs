//! Brace-, comment-, and string-aware code declaration & Markdown heading outline parser.

use std::path::Path;

use crate::workspace::line_hash;

use super::lexer::{try_parse_raw_string_start, try_skip_char_literal};

pub fn is_markdown_path(path: &Path) -> bool {
	matches!(
		path.extension()
			.and_then(|e| e.to_str())
			.map(|s| s.to_ascii_lowercase())
			.as_deref(),
		Some("md" | "markdown")
	)
}

pub(super) struct MarkdownHeading {
	pub line_no: usize,
	pub level: usize,
	pub title: String,
}

pub(super) fn collect_markdown_headings(
	lines: &[&str],
	max_hashes: usize,
) -> Vec<MarkdownHeading> {
	let mut out = Vec::new();
	let mut in_fence = false;

	for (idx, &line) in lines.iter().enumerate() {
		let trimmed = line.trim_start();
		if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
			in_fence = !in_fence;
			continue;
		}
		if in_fence {
			continue;
		}
		let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
		if (1..=max_hashes).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ')
		{
			let title = trimmed[hashes + 1..].trim().to_string();
			out.push(MarkdownHeading {
				line_no: idx + 1,
				level: hashes,
				title,
			});
		}
	}
	out
}

pub(super) fn extract_markdown_outline(lines: &[&str], max_depth: usize) -> Vec<String> {
	let max_hashes = (max_depth + 2).min(6);
	collect_markdown_headings(lines, max_hashes)
		.into_iter()
		.map(|h| {
			let raw_line = lines[h.line_no - 1];
			format!("{}#{}|{raw_line}", h.line_no, line_hash(raw_line))
		})
		.collect()
}

#[derive(Debug, Clone)]
pub struct ImportBlockSpan {
	pub start_line: usize,
	pub end_line: usize,
	pub count: usize,
}

#[derive(Debug, Clone)]
pub struct OutlineItem {
	pub full_start_line: usize,
	pub attr_start_line: Option<usize>,
	pub start_line: usize,
	pub end_line: usize,
	pub depth: usize,
	pub signature: String,
}

#[derive(Debug)]
struct PendingDecl {
	item_idx: usize,
	depth: usize,
	opened_brace: bool,
}

// Inlined on purpose: one call outlines a file, and when the compiler keeps it a call across
// the units it cuts the crate into, the outline of a file costs a tenth more.
#[inline]
pub(super) fn extract_code_outline(lines: &[&str], max_depth: usize) -> Vec<String> {
	let (imports, items) = collect_code_outline(lines, max_depth);
	let mut out = Vec::with_capacity(items.len() + usize::from(imports.is_some()));

	if let Some(imp) = imports {
		let start_hash = line_hash(lines[imp.start_line - 1]);
		let noun = if imp.count == 1 { "import" } else { "imports" };
		if imp.end_line > imp.start_line {
			let end_hash = line_hash(lines[imp.end_line - 1]);
			out.push(format!(
				"{}#{}..{}#{}|use ... ({} {noun})",
				imp.start_line, start_hash, imp.end_line, end_hash, imp.count
			));
		} else {
			out.push(format!(
				"{}#{}|use ... ({} {noun})",
				imp.start_line, start_hash, imp.count
			));
		}
	}

	for item in items {
		let start_hash = line_hash(lines[item.start_line - 1]);
		let indent = "  ".repeat(item.depth);
		let attr_suffix = match item.attr_start_line {
			Some(attr_line) if attr_line < item.start_line => {
				format!(
					"  [#[attr] {attr_line}#{}]",
					line_hash(lines[attr_line - 1])
				)
			}
			_ => String::new(),
		};

		if item.end_line > item.start_line {
			let end_hash = line_hash(lines[item.end_line - 1]);
			out.push(format!(
				"{}#{}..{}#{}|{}{}{}",
				item.start_line,
				start_hash,
				item.end_line,
				end_hash,
				indent,
				item.signature,
				attr_suffix
			));
		} else {
			out.push(format!(
				"{}#{}|{}{}{}",
				item.start_line, start_hash, indent, item.signature, attr_suffix
			));
		}
	}

	out
}

pub fn collect_code_outline(
	lines: &[&str],
	max_depth: usize,
) -> (Option<ImportBlockSpan>, Vec<OutlineItem>) {
	let mut items: Vec<OutlineItem> = Vec::new();
	let mut pending: Vec<PendingDecl> = Vec::new();

	let mut import_start: Option<usize> = None;
	let mut import_end: usize = 0;
	let mut import_count: usize = 0;
	let mut in_import_stmt = false;
	let mut imports_sealed = false;

	let mut brace_depth: usize = 0;
	let mut paren_depth: usize = 0;
	let mut block_comment_depth: usize = 0;
	let mut in_string = false;
	let mut raw_string_hashes: Option<usize> = None;

	for (idx, &line) in lines.iter().enumerate() {
		let line_no = idx + 1;

		let waiting_for_open = pending
			.last()
			.is_some_and(|p| !p.opened_brace && p.depth == brace_depth);

		if block_comment_depth == 0
			&& !in_string
			&& raw_string_hashes.is_none()
			&& paren_depth == 0
		{
			if !imports_sealed && brace_depth == 0 {
				let trimmed = strip_line_comment(line).trim();
				if in_import_stmt {
					import_end = line_no;
					if trimmed.ends_with(';') {
						in_import_stmt = false;
					}
				} else if has_keyword_head(trimmed, "use") {
					import_start.get_or_insert(line_no);
					import_end = line_no;
					import_count += 1;
					if !trimmed.ends_with(';') {
						in_import_stmt = true;
					}
				} else if !trimmed.is_empty()
					&& !trimmed.starts_with("//")
					&& !trimmed.starts_with("#![")
					&& import_start.is_some()
				{
					imports_sealed = true;
				}
			}

			if brace_depth < max_depth
				&& !waiting_for_open
				&& let Some(sig) = detect_declaration_signature(line)
			{
				if brace_depth == 0 && !sig.starts_with("pub use") {
					imports_sealed = true;
				}
				let (full_start_line, attr_start_line) = find_leading_preamble(lines, idx);
				let item_idx = items.len();
				items.push(OutlineItem {
					full_start_line,
					attr_start_line,
					start_line: line_no,
					end_line: line_no,
					depth: brace_depth,
					signature: sig,
				});
				pending.push(PendingDecl {
					item_idx,
					depth: brace_depth,
					opened_brace: false,
				});
			}
		}

		let bytes = line.as_bytes();
		let mut i = 0;
		while i < bytes.len() {
			if let Some(hashes) = raw_string_hashes {
				if bytes[i] == b'"'
					&& i + hashes < bytes.len()
					&& bytes[i + 1..=i + hashes].iter().all(|&b| b == b'#')
				{
					raw_string_hashes = None;
					i += hashes + 1;
				} else {
					i += 1;
				}
				continue;
			}

			if in_string {
				if bytes[i] == b'\\' {
					i = (i + 2).min(bytes.len());
				} else if bytes[i] == b'"' {
					in_string = false;
					i += 1;
				} else {
					i += 1;
				}
				continue;
			}

			if block_comment_depth > 0 {
				if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
					block_comment_depth += 1;
					i += 2;
				} else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
					block_comment_depth -= 1;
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
				block_comment_depth += 1;
				i += 2;
				continue;
			}

			if let Some((advance, hashes)) = try_parse_raw_string_start(bytes, i) {
				raw_string_hashes = Some(hashes);
				i += advance;
				continue;
			}

			if bytes[i] == b'"' {
				in_string = true;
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
					paren_depth += 1;
				}
				b')' | b']' => {
					paren_depth = paren_depth.saturating_sub(1);
				}
				b'{' => {
					if let Some(top) = pending.last_mut()
						&& !top.opened_brace
						&& top.depth == brace_depth
					{
						top.opened_brace = true;
					}
					brace_depth += 1;
				}
				b'}' => {
					brace_depth = brace_depth.saturating_sub(1);
					if in_import_stmt && brace_depth == 0 {
						import_end = line_no;
					}
					while let Some(top) = pending.last() {
						if top.opened_brace && top.depth == brace_depth {
							let finished = pending.pop().unwrap();
							items[finished.item_idx].end_line = line_no;
						} else {
							break;
						}
					}
				}
				b';' if paren_depth == 0 => {
					if in_import_stmt && brace_depth == 0 {
						import_end = line_no;
						in_import_stmt = false;
					}
					if let Some(top) = pending.last()
						&& !top.opened_brace
						&& top.depth == brace_depth
					{
						let finished = pending.pop().unwrap();
						items[finished.item_idx].end_line = line_no;
					}
				}
				_ => {}
			}

			i += 1;
		}
	}

	let imports = import_start.map(|start_line| ImportBlockSpan {
		start_line,
		end_line: import_end.max(start_line),
		count: import_count,
	});

	(imports, items)
}

/// Walk upward from `decl_idx` across contiguous `///` doc comments and `#[...]` attributes.
fn find_leading_preamble(lines: &[&str], decl_idx: usize) -> (usize, Option<usize>) {
	let mut full_start = decl_idx + 1;
	let mut attr_start: Option<usize> = None;
	let mut bracket_balance: isize = 0;
	let mut i = decl_idx;

	while i > 0 {
		i -= 1;
		let trimmed = lines[i].trim();
		if trimmed.is_empty() {
			break;
		}

		if bracket_balance > 0 {
			for b in trimmed.bytes() {
				match b {
					b']' => bracket_balance += 1,
					b'[' => bracket_balance -= 1,
					_ => {}
				}
			}
			full_start = i + 1;
			if trimmed.starts_with("#[") && bracket_balance <= 0 {
				bracket_balance = 0;
				attr_start = Some(i + 1);
			}
			continue;
		}

		if trimmed.starts_with("///") || trimmed.starts_with("#[") {
			full_start = i + 1;
			if trimmed.starts_with("#[") {
				attr_start = Some(i + 1);
			}
			continue;
		}

		if trimmed.ends_with(']') && !trimmed.starts_with("#![") && !trimmed.ends_with(';') {
			let closes = trimmed.bytes().filter(|&b| b == b']').count() as isize;
			let opens = trimmed.bytes().filter(|&b| b == b'[').count() as isize;
			if closes > opens {
				bracket_balance = closes - opens;
				full_start = i + 1;
				continue;
			}
		}

		break;
	}

	(full_start, attr_start)
}

pub(super) fn signature_matches(sig: &str, query: &str) -> bool {
	if let Some(name) = extract_primary_name(sig)
		&& name.eq_ignore_ascii_case(query)
	{
		return true;
	}
	sig.to_ascii_lowercase()
		.contains(&query.to_ascii_lowercase())
}

pub fn extract_primary_name(sig: &str) -> Option<String> {
	let mut rest = sig.trim();
	while let Some(after) = strip_pub_qualifier(rest)
		.or_else(|| strip_keyword_prefix(rest, "default"))
		.or_else(|| strip_keyword_prefix(rest, "async"))
		.or_else(|| strip_keyword_prefix(rest, "unsafe"))
		.or_else(|| strip_keyword_prefix(rest, "const"))
	{
		rest = after.trim_start();
		if has_keyword_head(rest, "fn") {
			break;
		}
	}

	for kw in [
		"fn",
		"struct",
		"enum",
		"trait",
		"mod",
		"type",
		"const",
		"static",
		"class",
		"interface",
		"def",
		"function",
	] {
		if let Some(after) = strip_keyword_prefix(rest, kw) {
			let ident: String = after
				.trim_start()
				.chars()
				.take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
				.collect();
			if !ident.is_empty() {
				return Some(ident);
			}
		}
	}

	if has_keyword_head(rest, "impl") {
		let after_impl = rest.strip_prefix("impl")?.trim_start();
		let target = if let Some(stripped) = skip_angle_generics(after_impl) {
			stripped.trim_start()
		} else {
			after_impl
		};
		let ident_source = if let Some((_, rhs)) = target.split_once(" for ") {
			rhs.trim_start()
		} else {
			target
		};
		let ident: String = ident_source
			.chars()
			.take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
			.collect();
		if !ident.is_empty() {
			return Some(ident);
		}
	}

	None
}

fn skip_angle_generics(s: &str) -> Option<&str> {
	if !s.starts_with('<') {
		return Some(s);
	}
	let mut depth = 0usize;
	for (idx, ch) in s.char_indices() {
		match ch {
			'<' => depth += 1,
			'>' => {
				depth = depth.saturating_sub(1);
				if depth == 0 {
					return Some(&s[idx + 1..]);
				}
			}
			_ => {}
		}
	}
	None
}

fn detect_declaration_signature(raw_line: &str) -> Option<String> {
	let trimmed = strip_line_comment(raw_line).trim();
	if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
		return None;
	}

	let mut rest = trimmed;
	let mut had_pub = false;

	loop {
		if let Some(after_pub) = strip_pub_qualifier(rest) {
			had_pub = true;
			rest = after_pub.trim_start();
			continue;
		}
		if let Some(after) = strip_keyword_prefix(rest, "default")
			.or_else(|| strip_keyword_prefix(rest, "async"))
			.or_else(|| strip_keyword_prefix(rest, "unsafe"))
		{
			rest = after.trim_start();
			continue;
		}
		if let Some(after_extern) = strip_keyword_prefix(rest, "extern") {
			let after_extern = after_extern.trim_start();
			rest = if let Some(after_abi) = after_extern.strip_prefix('"') {
				after_abi
					.find('"')
					.map(|end| after_extern[end + 2..].trim_start())
					.unwrap_or(after_extern)
			} else {
				after_extern
			};
			continue;
		}
		if let Some(after_const) = strip_keyword_prefix(rest, "const") {
			let next = after_const.trim_start();
			if strip_keyword_prefix(next, "fn").is_some()
				|| strip_keyword_prefix(next, "unsafe").is_some()
			{
				rest = next;
				continue;
			}
		}
		break;
	}

	let is_decl = [
		"fn",
		"struct",
		"enum",
		"trait",
		"impl",
		"mod",
		"type",
		"const",
		"static",
		"class",
		"interface",
		"def",
		"function",
	]
	.iter()
	.any(|kw| has_keyword_head(rest, kw))
		|| rest.starts_with("macro_rules!")
		|| (had_pub && has_keyword_head(rest, "use"));

	if !is_decl {
		return None;
	}

	let clean = trimmed
		.trim_end_matches('{')
		.trim_end()
		.chars()
		.take(140)
		.collect::<String>();
	Some(clean)
}

fn strip_pub_qualifier(s: &str) -> Option<&str> {
	let after = s.strip_prefix("pub")?;
	if after.starts_with(char::is_whitespace) {
		return Some(after);
	}
	if let Some(in_parens) = after.strip_prefix('(') {
		let close = in_parens.find(')')?;
		let rest = &in_parens[close + 1..];
		if rest.is_empty() || rest.starts_with(char::is_whitespace) {
			return Some(rest);
		}
	}
	None
}

fn strip_keyword_prefix<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
	let after = s.strip_prefix(kw)?;
	if after.starts_with(char::is_whitespace) {
		Some(after)
	} else {
		None
	}
}

fn has_keyword_head(s: &str, kw: &str) -> bool {
	let Some(after) = s.strip_prefix(kw) else {
		return false;
	};
	after.starts_with(char::is_whitespace) || after.starts_with('<') || after.starts_with('(')
}

fn strip_line_comment(line: &str) -> &str {
	let bytes = line.as_bytes();
	let mut in_str = false;
	let mut i = 0;
	while i < bytes.len() {
		if in_str {
			if bytes[i] == b'\\' {
				i += 2;
				continue;
			}
			if bytes[i] == b'"' {
				in_str = false;
			}
		} else if bytes[i] == b'"' {
			in_str = true;
		} else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
			return &line[..i];
		}
		i += 1;
	}
	line
}
