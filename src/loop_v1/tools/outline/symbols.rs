//! Scoped/multi-symbol span resolution and workspace-wide symbol + reference locator.

use core::result::Result;
use std::collections::HashSet;

use rig::tool::ToolExecutionError;

use super::{
	collect_outline_files,
	lexer::{find_ident_offsets, rust_code_byte_ranges},
	parser::{
		OutlineItem, collect_code_outline, collect_markdown_headings, extract_primary_name,
		is_markdown_path, signature_matches,
	},
};
use crate::loop_v1::tools::workspace::{
	MAX_TOOL_FILE_BYTES, display_relative, is_secret_path, line_hash, read_bounded_utf8,
	resolve_workspace_path, split_file_lines,
};

const MAX_SYMBOL_SCAN_DEPTH: usize = 4;
const MAX_SYMBOL_REF_LINES: usize = 60;

pub(super) fn locate_workspace_symbol(
	raw_targets: &[String],
	raw_query: &str,
) -> Result<String, ToolExecutionError> {
	let query = raw_query.trim();
	let leaf_ident = query.rsplit("::").next().unwrap_or(query).trim();
	let mut files = Vec::new();
	let mut visited = HashSet::new();
	let mut truncated_files = false;
	for raw in raw_targets {
		let p = resolve_workspace_path(raw)?;
		collect_outline_files(&p, &mut visited, &mut files, &mut truncated_files, 400)?;
	}

	let mut defs = Vec::new();
	let mut ref_sections = Vec::new();
	let mut total_refs = 0usize;
	let mut refs_truncated = false;

	for path in &files {
		if is_secret_path(path) {
			continue;
		}
		let Ok(raw) = read_bounded_utf8(path, MAX_TOOL_FILE_BYTES) else {
			continue;
		};
		let split = split_file_lines(&raw);
		if split.lines.is_empty() {
			continue;
		}
		let rel = display_relative(path);
		let is_md = is_markdown_path(path);

		let mut def_lines: HashSet<usize> = HashSet::new();
		if !is_md {
			let (_, items) = collect_code_outline(&split.lines, MAX_SYMBOL_SCAN_DEPTH);
			for it in &items {
				let matches_q = extract_primary_name(&it.signature)
					.is_some_and(|n| n == query || n == leaf_ident)
					|| (query.contains("::") && signature_matches(&it.signature, query));
				if matches_q {
					def_lines.insert(it.start_line);
					let sh = line_hash(split.lines[it.start_line - 1]);
					if it.end_line > it.start_line {
						let eh = line_hash(split.lines[it.end_line - 1]);
						defs.push(format!(
							"  {rel}:{}#{sh}..{}#{eh}|{}",
							it.start_line, it.end_line, it.signature
						));
					} else {
						defs.push(format!("  {rel}:{}#{sh}|{}", it.start_line, it.signature));
					}
				}
			}
		}

		if refs_truncated || is_md || leaf_ident.is_empty() {
			continue;
		}

		let code_ranges = rust_code_byte_ranges(&raw);
		let mut line_starts = Vec::with_capacity(split.lines.len());
		let mut offset = 0usize;
		for l in raw.split('\n') {
			line_starts.push(offset);
			offset += l.len() + 1;
		}

		let mut matched_lines: Vec<usize> = Vec::new();
		for (lo, hi) in code_ranges {
			for rel_off in find_ident_offsets(&raw[lo..hi], leaf_ident) {
				let abs_off = lo + rel_off;
				let line_idx = match line_starts.binary_search(&abs_off) {
					Ok(idx) => idx,
					Err(ins) => ins.saturating_sub(1),
				};
				let line_no = line_idx + 1;
				if !def_lines.contains(&line_no) && matched_lines.last() != Some(&line_no) {
					if total_refs >= MAX_SYMBOL_REF_LINES {
						refs_truncated = true;
						break;
					}
					total_refs += 1;
					matched_lines.push(line_no);
				}
			}
			if refs_truncated {
				break;
			}
		}

		if !matched_lines.is_empty() {
			let mut block = format!("  {rel}:");
			for ln in matched_lines {
				if let Some(&txt) = split.lines.get(ln - 1) {
					let h = line_hash(txt);
					let snippet: String = txt.chars().take(160).collect();
					block.push_str(&format!("\n    {ln}#{h}|{snippet}"));
				}
			}
			ref_sections.push(block);
		}
	}

	let mut out = format!(
		"symbol '{query}': {} definition(s), {total_refs} reference line(s)",
		defs.len()
	);
	if refs_truncated {
		out.push_str(&format!(" [refs truncated at {MAX_SYMBOL_REF_LINES}]"));
	}
	if !defs.is_empty() {
		out.push_str(&format!("\ndefinitions:\n{}", defs.join("\n")));
	}
	if !ref_sections.is_empty() {
		out.push_str(&format!("\nreferences:\n{}", ref_sections.join("\n")));
	}
	Ok(out)
}

/// Resolve 1-based inclusive `(start_line, end_line)` spans for a symbol or Markdown section.
pub(crate) fn find_symbol_spans(
	lines: &[&str],
	is_markdown: bool,
	raw_query: &str,
) -> Result<Vec<(usize, usize)>, String> {
	let query = raw_query.trim();
	if query.is_empty() {
		return Err("`symbol` query cannot be empty".to_string());
	}

	if is_markdown {
		let headings = collect_markdown_headings(lines, 6);
		let q_lower = query.trim_start_matches('#').trim().to_ascii_lowercase();
		let mut spans = Vec::new();

		for (idx, h) in headings.iter().enumerate() {
			if h.title.to_ascii_lowercase().contains(&q_lower) {
				let end_line = headings[idx + 1..]
					.iter()
					.find(|next| next.level <= h.level)
					.map(|next| next.line_no - 1)
					.unwrap_or(lines.len());
				spans.push((h.line_no, end_line.max(h.line_no)));
			}
		}

		if spans.is_empty() {
			let available: Vec<_> =
				headings.iter().take(20).map(|h| h.title.as_str()).collect();
			return Err(format!(
				"heading '{query}' not found (available headings: {})",
				if available.is_empty() {
					"none".to_string()
				} else {
					available.join(", ")
				}
			));
		}
		return Ok(spans);
	}

	let (_, items) = collect_code_outline(lines, MAX_SYMBOL_SCAN_DEPTH);
	let spans = match_code_symbol_spans(&items, query);
	if !spans.is_empty() {
		return Ok(spans);
	}

	let available: Vec<String> = items
		.iter()
		.take(25)
		.map(|it| extract_primary_name(&it.signature).unwrap_or_else(|| it.signature.clone()))
		.collect();
	Err(format!(
		"symbol '{query}' not found (available declarations: {})",
		if available.is_empty() {
			"none".to_string()
		} else {
			available.join(", ")
		}
	))
}

/// Resolve multiple symbol or Markdown heading queries against `lines` in a single pass.
pub(crate) fn find_multi_symbol_spans(
	lines: &[&str],
	is_markdown: bool,
	queries: &[String],
) -> Result<Vec<(usize, usize)>, String> {
	if queries.is_empty() {
		return Err("`symbol` query cannot be empty".to_string());
	}
	if is_markdown || queries.len() == 1 {
		let mut all = Vec::new();
		for q in queries {
			all.extend(find_symbol_spans(lines, is_markdown, q)?);
		}
		return Ok(all);
	}

	let (_, items) = collect_code_outline(lines, MAX_SYMBOL_SCAN_DEPTH);
	let mut all = Vec::new();
	for raw_q in queries {
		let q = raw_q.trim();
		if q.is_empty() {
			continue;
		}
		let matched = match_code_symbol_spans(&items, q);
		if matched.is_empty() {
			let available: Vec<String> = items
				.iter()
				.take(20)
				.map(|it| {
					extract_primary_name(&it.signature).unwrap_or_else(|| it.signature.clone())
				})
				.collect();
			return Err(format!(
				"symbol '{q}' not found (available: {})",
				if available.is_empty() {
					"none".to_string()
				} else {
					available.join(", ")
				}
			));
		}
		all.extend(matched);
	}
	Ok(all)
}

/// Build a compact 1-line summary of declarations starting after `after_line` when `read_file` truncates.
pub(crate) fn summarize_remaining_symbols(
	lines: &[&str],
	is_markdown: bool,
	after_line: usize,
) -> Option<String> {
	if is_markdown {
		let rest: Vec<String> = collect_markdown_headings(lines, 3)
			.into_iter()
			.filter(|h| h.line_no > after_line)
			.take(12)
			.map(|h| format!("L{} {}", h.line_no, h.title))
			.collect();
		return (!rest.is_empty())
			.then(|| format!("[remaining headings: {}]", rest.join(", ")));
	}

	let (_, items) = collect_code_outline(lines, 2);
	let rest: Vec<String> = items
		.iter()
		.filter(|it| it.start_line > after_line)
		.take(14)
		.map(|it| {
			let name =
				extract_primary_name(&it.signature).unwrap_or_else(|| it.signature.clone());
			format!("L{} {name}", it.start_line)
		})
		.collect();
	(!rest.is_empty()).then(|| format!("[remaining symbols: {}]", rest.join(", ")))
}

pub(crate) fn match_code_symbol_spans(
	items: &[OutlineItem],
	query: &str,
) -> Vec<(usize, usize)> {
	if let Some((container_q, member_q)) = query.rsplit_once("::") {
		let container_q = container_q.trim();
		let member_q = member_q.trim();
		let mut scoped = Vec::new();

		for container in items {
			if signature_matches(&container.signature, container_q) {
				for child in items {
					if child.start_line > container.start_line
						&& child.end_line <= container.end_line
						&& signature_matches(&child.signature, member_q)
					{
						scoped.push((child.full_start_line, child.end_line));
					}
				}
			}
		}
		if !scoped.is_empty() {
			return scoped;
		}
	}

	let exact: Vec<(usize, usize)> = items
		.iter()
		.filter(|it| {
			extract_primary_name(&it.signature).is_some_and(|name| name == query)
				|| it.signature == query
		})
		.map(|it| (it.full_start_line, it.end_line))
		.collect();

	if !exact.is_empty() {
		return exact;
	}

	items
		.iter()
		.filter(|it| signature_matches(&it.signature, query))
		.map(|it| (it.full_start_line, it.end_line))
		.collect()
}
