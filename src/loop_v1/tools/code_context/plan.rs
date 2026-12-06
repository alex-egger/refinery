//! Plan construction: outline-parse the loaded files and flatten deterministic, budgeted
//! output sections with plan fingerprints.

use std::collections::HashSet;

use crate::loop_v1::tools::outline::{
	collect_code_outline, extract_primary_name, find_ident_offsets, rust_code_byte_ranges,
};
use crate::loop_v1::tools::workspace::{
	content_revision, fnv1a64, line_hash, split_file_lines,
};

use super::query::{Detail, NormalizedQuery};
use super::render::{clip_chars, clip_line};
use super::scope::{Decl, Scope};

const MAX_HEADER_FILES: usize = 24;
const FILES_PER_HEADER_LINE: usize = 3;
const MAX_SCAN_DEPTH: usize = 4;
const MAX_TOP_DEFS_PER_FILE: usize = 12;
const MAX_DEFS_PER_SYMBOL: usize = 8;
const MAX_REF_FILES_PER_SYMBOL: usize = 6;
const MAX_REF_LINES_PER_FILE: usize = 8;
const MAX_TESTS: usize = 12;
const FULL_BODY_LINES: usize = 48;
const TEST_BODY_LINES: usize = 24;
const MAX_IMPORTS_PER_FILE: usize = 10;
const IMPORT_SCAN_LIMIT: usize = 120;
const MAX_MODS_PER_FILE: usize = 12;

/// Fully rendered, flattened plan plus cursor-validation metadata.
pub(super) struct Plan {
	/// Flattened output lines (headers, section headings, entry lines) in deterministic order.
	pub(super) lines: Vec<String>,
	pub(super) sections: Vec<SectionMeta>,
	pub(super) plan_fp: u64,
}

pub(super) struct SectionMeta {
	pub(super) name: &'static str,
	pub(super) start: usize,
	pub(super) end: usize,
	pub(super) entries: usize,
}

/// One deduplicated render unit inside a section.
struct Entry {
	lines: Vec<String>,
}

/// Owned file content loaded from the sandboxed scope.
pub(super) struct LoadedFile {
	pub(super) rel: String,
	pub(super) content: String,
}

/// Borrowed per-file analysis view used while building the plan.
struct FileData<'a> {
	rel: &'a str,
	content: &'a str,
	lines: Vec<&'a str>,
	decls: Vec<Decl>,
	import_span: Option<(usize, usize)>,
	revision: String,
}

/// `[symbol][file] -> sorted unique 1-based line numbers` of identifier occurrences.
struct IdentMatrix {
	rows: Vec<Vec<Vec<usize>>>,
}

// ── Plan construction ─────────────────────────────────────────────────────────

pub(super) fn build_plan(q: &NormalizedQuery, scope: &Scope) -> Plan {
	let files = prepare_file_data(scope);
	let mut lines: Vec<String> = Vec::new();
	let mut sections: Vec<SectionMeta> = Vec::new();

	lines.push(format!(
		"code_context qfp={:08x} detail={} budget={} sections={}",
		q.fingerprint,
		q.detail.name(),
		q.token_budget,
		q.include.names().join(",")
	));
	if !q.symbols.is_empty() {
		lines.push(clip_line(&format!("symbols: {}", q.symbols.join(", "))));
	}
	if !q.paths.is_empty() {
		lines.push(clip_line(&format!("paths: {}", q.paths.join(", "))));
	}
	if files.is_empty() {
		lines.push("files: (no Rust source files in scope)".to_string());
	} else {
		let listed: Vec<&FileData<'_>> = files.iter().take(MAX_HEADER_FILES).collect();
		for (ci, chunk) in listed.chunks(FILES_PER_HEADER_LINE).enumerate() {
			let mut line = String::from(if ci == 0 { "files: " } else { "files+: " });
			for (i, f) in chunk.iter().enumerate() {
				if i > 0 {
					line.push_str(", ");
				}
				line.push_str(&clip_chars(f.rel, 30));
				line.push('@');
				line.push_str(&f.revision);
			}
			lines.push(line);
		}
		if files.len() > MAX_HEADER_FILES {
			lines.push(format!(
				"files+: (+{} more)",
				files.len() - MAX_HEADER_FILES
			));
		}
	}
	for note in &scope.notes {
		lines.push(clip_line(note));
	}

	let ident = IdentMatrix::build(q, &files);

	if q.include.definitions {
		let mut keys = HashSet::new();
		push_section(
			"definitions",
			definitions_entries(q, &files, &mut keys),
			&mut lines,
			&mut sections,
		);
	}
	if q.include.references {
		let mut keys = HashSet::new();
		push_section(
			"references",
			usage_entries(q, &files, &ident, &mut keys, false),
			&mut lines,
			&mut sections,
		);
	}
	if q.include.calls {
		let mut keys = HashSet::new();
		push_section(
			"calls",
			usage_entries(q, &files, &ident, &mut keys, true),
			&mut lines,
			&mut sections,
		);
	}
	if q.include.tests {
		let mut keys = HashSet::new();
		push_section(
			"tests",
			tests_entries(q, &files, &ident, &mut keys),
			&mut lines,
			&mut sections,
		);
	}
	if q.include.imports {
		let mut keys = HashSet::new();
		push_section(
			"imports",
			imports_entries(&files, &mut keys),
			&mut lines,
			&mut sections,
		);
	}
	if q.include.module_map {
		let mut keys = HashSet::new();
		push_section(
			"module_map",
			module_map_entries(&files, &mut keys),
			&mut lines,
			&mut sections,
		);
	}

	// Plan fingerprint binds file revisions + section layout so stale cursors fail loudly.
	let mut fp_src = String::new();
	fp_src.push_str(&format!("lines={}\n", lines.len()));
	for s in &sections {
		fp_src.push_str(&format!(
			"sec={},{},{},{}\n",
			s.name, s.start, s.end, s.entries
		));
	}
	for f in &files {
		fp_src.push_str(&format!("file={},{}\n", f.rel, f.revision));
	}
	for note in &scope.notes {
		fp_src.push_str(format!("note={note}\n").as_str());
	}
	let plan_fp = fnv1a64(fp_src.as_bytes());

	Plan {
		lines,
		sections,
		plan_fp,
	}
}

/// Outline-parse each loaded file into a borrowed analysis view (symbol pre-filter applied).
fn prepare_file_data(scope: &Scope) -> Vec<FileData<'_>> {
	scope
		.loaded
		.iter()
		.map(|lf| {
			let split = split_file_lines(&lf.content);
			let (import_span, items) = collect_code_outline(&split.lines, MAX_SCAN_DEPTH);
			FileData {
				rel: lf.rel.as_str(),
				content: lf.content.as_str(),
				lines: split.lines,
				decls: items
					.iter()
					.map(|it| Decl {
						full_start_line: it.full_start_line,
						start_line: it.start_line,
						end_line: it.end_line,
						depth: it.depth,
						attr_start_line: it.attr_start_line,
						signature: it.signature.clone(),
					})
					.collect(),
				import_span: import_span.map(|s| (s.start_line, s.end_line)),
				revision: content_revision(&lf.content),
			}
		})
		.collect()
}

fn push_section(
	name: &'static str,
	entries: Vec<Entry>,
	lines: &mut Vec<String>,
	sections: &mut Vec<SectionMeta>,
) {
	let count = entries.len();
	let start = lines.len();
	lines.push(format!("## {name} ({count} entries)"));
	for e in entries {
		for l in e.lines {
			lines.push(l);
		}
	}
	sections.push(SectionMeta {
		name,
		start,
		end: lines.len(),
		entries: count,
	});
}

impl IdentMatrix {
	fn build(q: &NormalizedQuery, files: &[FileData<'_>]) -> Self {
		let needed = q.include.references || q.include.calls || q.include.tests;
		if !needed || q.symbols.is_empty() {
			return Self { rows: Vec::new() };
		}
		let rows = q
			.symbols
			.iter()
			.map(|sym| {
				files
					.iter()
					.map(|f| ident_lines_for(f, sym))
					.collect::<Vec<_>>()
			})
			.collect();
		Self { rows }
	}

	fn lines_for(&self, sym_idx: usize, file_idx: usize) -> &[usize] {
		self.rows
			.get(sym_idx)
			.and_then(|r| r.get(file_idx))
			.map(Vec::as_slice)
			.unwrap_or(&[])
	}
}

/// Comment/string-aware scan for whole-word identifier occurrences of `sym`'s leaf, returning
/// deduped 1-based line numbers (mirrors the outline symbol locator's approach).
fn ident_lines_for(f: &FileData<'_>, sym: &str) -> Vec<usize> {
	let leaf = sym.rsplit("::").next().unwrap_or(sym).trim();
	if leaf.is_empty() || !f.content.contains(leaf) {
		return Vec::new();
	}

	let mut line_starts = Vec::with_capacity(f.lines.len());
	let mut offset = 0usize;
	for l in f.content.split('\n') {
		line_starts.push(offset);
		offset += l.len() + 1;
	}

	let mut out: Vec<usize> = Vec::new();
	for (lo, hi) in rust_code_byte_ranges(f.content) {
		for rel_off in find_ident_offsets(&f.content[lo..hi], leaf) {
			let abs = lo + rel_off;
			let line_idx = match line_starts.binary_search(&abs) {
				Ok(idx) => idx,
				Err(ins) => ins.saturating_sub(1),
			};
			let line_no = line_idx + 1;
			if out.last() != Some(&line_no) {
				out.push(line_no);
			}
		}
	}
	out
}

/// Declarations in `f` matching `sym` (leaf name match; `Type::member` scoped into containers).
fn match_decls<'f>(f: &'f FileData<'_>, sym: &str) -> Vec<&'f Decl> {
	let trimmed = sym.trim();
	let leaf = trimmed.rsplit("::").next().unwrap_or(trimmed);
	let mut matched: Vec<&'f Decl> = f
		.decls
		.iter()
		.filter(|d| {
			extract_primary_name(&d.signature).is_some_and(|n| n == leaf || n == trimmed)
		})
		.collect();
	if let Some((container, _member)) = trimmed.split_once("::") {
		let containers: Vec<(usize, usize)> = f
			.decls
			.iter()
			.filter(|d| extract_primary_name(&d.signature).is_some_and(|n| n == container))
			.map(|d| (d.start_line, d.end_line))
			.collect();
		if !containers.is_empty() {
			let scoped: Vec<&'f Decl> = matched
				.iter()
				.filter(|d| {
					containers
						.iter()
						.any(|(s, e)| d.start_line > *s && d.end_line <= *e)
				})
				.copied()
				.collect();
			if !scoped.is_empty() {
				matched = scoped;
			}
		}
	}
	matched
}

/// Anchored `rel:LINE#HASH[..LINE#HASH]|signature` line for a declaration.
fn anchor_decl(f: &FileData<'_>, d: &Decl) -> String {
	let start_txt = f.lines.get(d.start_line - 1).copied().unwrap_or("");
	if d.end_line > d.start_line && d.end_line <= f.lines.len() {
		let end_txt = f.lines[d.end_line - 1];
		format!(
			"{}:{}#{}..{}#{}|{}",
			f.rel,
			d.start_line,
			line_hash(start_txt),
			d.end_line,
			line_hash(end_txt),
			d.signature
		)
	} else {
		format!(
			"{}:{}#{}|{}",
			f.rel,
			d.start_line,
			line_hash(start_txt),
			d.signature
		)
	}
}

/// Bounded anchored body lines for a declaration (used by `detail: full`).
fn body_lines(f: &FileData<'_>, d: &Decl, max_lines: usize) -> Vec<String> {
	let mut out = Vec::new();
	if d.end_line <= d.start_line {
		return out;
	}
	let end = d.end_line.min(d.start_line + max_lines);
	let mut n = d.start_line + 1;
	while n <= end && n <= f.lines.len() {
		if let Some(&txt) = f.lines.get(n - 1) {
			out.push(clip_line(&format!("  {}#{}|{}", n, line_hash(txt), txt)));
		}
		n += 1;
	}
	if d.end_line > end {
		out.push(format!(
			"  (+{} more body line(s) — use read_file for the full span)",
			d.end_line - end
		));
	}
	out
}

fn is_test_decl(f: &FileData<'_>, d: &Decl) -> bool {
	let name = extract_primary_name(&d.signature).unwrap_or_default();
	if name.starts_with("test") {
		return true;
	}
	d.attr_start_line.is_some_and(|a| {
		(a..d.start_line).any(|ln| {
			f.lines
				.get(ln - 1)
				.is_some_and(|l| l.trim_start().starts_with("#[") && l.contains("test"))
		})
	})
}

fn is_mod_decl(signature: &str) -> bool {
	let mut s = signature.trim();
	for qual in ["pub(crate) ", "pub(super) ", "pub "] {
		if let Some(rest) = s.strip_prefix(qual) {
			s = rest;
			break;
		}
	}
	s.starts_with("mod ")
}

fn fallback_import_span(f: &FileData<'_>) -> Option<(usize, usize)> {
	let mut start = None;
	let mut end = 0usize;
	for (i, l) in f.lines.iter().enumerate().take(IMPORT_SCAN_LIMIT) {
		let t = l.trim_start();
		if t.starts_with("use ") || t.starts_with("pub use ") {
			start.get_or_insert(i + 1);
			end = i + 1;
		}
	}
	start.map(|s| (s, end))
}

// ── Section builders ─────────────────────────────────────────────────────────

fn definitions_entries(
	q: &NormalizedQuery,
	files: &[FileData<'_>],
	keys: &mut HashSet<String>,
) -> Vec<Entry> {
	let mut out = Vec::new();
	if q.symbols.is_empty() {
		// Path-driven: compact per-file structure digest of top-level declarations.
		for f in files {
			let top: Vec<&Decl> = f.decls.iter().filter(|d| d.depth == 0).collect();
			if top.is_empty() {
				continue;
			}
			if !keys.insert(format!("defpath:{}", f.rel)) {
				continue;
			}
			let shown = top.len().min(MAX_TOP_DEFS_PER_FILE);
			let mut lines = vec![format!("{}: {} top-level declaration(s)", f.rel, top.len())];
			for d in &top[..shown] {
				lines.push(clip_line(&anchor_decl(f, d)));
				if matches!(q.detail, Detail::Full) {
					lines.extend(body_lines(f, d, FULL_BODY_LINES));
				}
			}
			if top.len() > shown {
				lines.push(format!(
					"  (+{} more — pass `symbols` to narrow)",
					top.len() - shown
				));
			}
			out.push(Entry { lines });
		}
		return out;
	}

	for sym in &q.symbols {
		let mut emitted = 0usize;
		let mut omitted = 0usize;
		for f in files {
			for d in match_decls(f, sym) {
				if emitted >= MAX_DEFS_PER_SYMBOL {
					omitted += 1;
					continue;
				}
				if !keys.insert(format!("def:{sym}:{}:{}", f.rel, d.full_start_line)) {
					continue;
				}
				emitted += 1;
				let mut lines = vec![clip_line(&anchor_decl(f, d))];
				if matches!(q.detail, Detail::Full) {
					lines.extend(body_lines(f, d, FULL_BODY_LINES));
				}
				out.push(Entry { lines });
			}
		}
		if emitted == 0 {
			out.push(Entry {
				lines: vec![format!("(0 definitions found for '{sym}' in scope)")],
			});
		} else if omitted > 0 {
			out.push(Entry {
				lines: vec![format!(
					"(+{omitted} more definition(s) for '{sym}' omitted for budget; narrow with \
`paths`)"
				)],
			});
		}
	}
	out
}

/// Shared builder for `references` and `calls` sections (grouped by file, deduped, capped).
fn usage_entries(
	q: &NormalizedQuery,
	files: &[FileData<'_>],
	ident: &IdentMatrix,
	keys: &mut HashSet<String>,
	calls_only: bool,
) -> Vec<Entry> {
	let mut out = Vec::new();
	let what = if calls_only {
		"call sites"
	} else {
		"references"
	};
	if q.symbols.is_empty() {
		out.push(Entry {
			lines: vec![format!("(pass `symbols` to resolve {what})")],
		});
		return out;
	}

	for (si, sym) in q.symbols.iter().enumerate() {
		let leaf = sym.rsplit("::").next().unwrap_or(sym);
		let mut files_shown = 0usize;
		let mut files_omitted = 0usize;
		for (fi, f) in files.iter().enumerate() {
			let def_lines: HashSet<usize> = match_decls(f, sym)
				.iter()
				.flat_map(|d| [d.start_line, d.full_start_line])
				.collect();
			let mut found: Vec<usize> = ident
				.lines_for(si, fi)
				.iter()
				.copied()
				.filter(|ln| !def_lines.contains(ln))
				.collect();
			if calls_only {
				let needle = format!("{leaf}(");
				found.retain(|ln| {
					f.lines
						.get(ln - 1)
						.is_some_and(|l| l.contains(needle.as_str()))
				});
			}
			if found.is_empty() {
				continue;
			}
			if files_shown >= MAX_REF_FILES_PER_SYMBOL {
				files_omitted += 1;
				continue;
			}
			if !keys.insert(format!(
				"{}:{sym}:{}",
				if calls_only { "call" } else { "ref" },
				f.rel
			)) {
				continue;
			}
			files_shown += 1;
			let shown = found.len().min(MAX_REF_LINES_PER_FILE);
			let noun = if calls_only {
				"call site(s)"
			} else {
				"reference line(s)"
			};
			let mut lines = vec![format!("{}: '{sym}' at {} {noun}", f.rel, found.len())];
			for ln in &found[..shown] {
				if let Some(&txt) = f.lines.get(ln - 1) {
					lines.push(clip_line(&format!("  {}#{}|{}", ln, line_hash(txt), txt)));
				}
			}
			if found.len() > shown {
				lines.push(format!(
					"  (+{} more line(s) in {})",
					found.len() - shown,
					f.rel
				));
			}
			out.push(Entry { lines });
		}
		if files_omitted > 0 {
			out.push(Entry {
				lines: vec![format!(
					"(+{files_omitted} more file(s) with '{sym}' {what} omitted for budget; \
narrow with `paths`)"
				)],
			});
		}
	}
	out
}

/// Nearby related tests: `#[test]`-style fns whose name mentions a symbol or whose body
/// references it (within the already-scoped file set).
fn tests_entries(
	q: &NormalizedQuery,
	files: &[FileData<'_>],
	ident: &IdentMatrix,
	keys: &mut HashSet<String>,
) -> Vec<Entry> {
	let mut out = Vec::new();
	let mut omitted = 0usize;
	for (fi, f) in files.iter().enumerate() {
		for d in f.decls.iter().filter(|d| is_test_decl(f, d)) {
			let related = q.symbols.is_empty()
				|| q.symbols.iter().enumerate().any(|(si, sym)| {
					let leaf = sym.rsplit("::").next().unwrap_or(sym);
					let name = extract_primary_name(&d.signature).unwrap_or_default();
					name.to_lowercase().contains(&leaf.to_lowercase())
						|| ident
							.lines_for(si, fi)
							.iter()
							.any(|&ln| ln >= d.start_line && ln <= d.end_line)
				});
			if !related {
				continue;
			}
			if out.len() >= MAX_TESTS {
				omitted += 1;
				continue;
			}
			if !keys.insert(format!("test:{}:{}", f.rel, d.full_start_line)) {
				continue;
			}
			let mut lines = vec![clip_line(&anchor_decl(f, d))];
			if matches!(q.detail, Detail::Full) {
				lines.extend(body_lines(f, d, TEST_BODY_LINES));
			}
			out.push(Entry { lines });
		}
	}
	if omitted > 0 {
		out.push(Entry {
			lines: vec![format!("(+{omitted} more related test(s) omitted)")],
		});
	}
	if out.is_empty() {
		out.push(Entry {
			lines: vec!["(no related test functions found in scope)".to_string()],
		});
	}
	out
}

fn imports_entries(files: &[FileData<'_>], keys: &mut HashSet<String>) -> Vec<Entry> {
	let mut out = Vec::new();
	for f in files {
		let Some((start, end)) = f.import_span.or_else(|| fallback_import_span(f)) else {
			continue;
		};
		let stmts: Vec<(usize, &str)> = (start..=end.min(f.lines.len()))
			.filter_map(|ln| {
				let &txt = f.lines.get(ln - 1)?;
				let t = txt.trim_start();
				(t.starts_with("use ") || t.starts_with("pub use ")).then_some((ln, txt))
			})
			.collect();
		if stmts.is_empty() {
			continue;
		}
		if !keys.insert(format!("imports:{}", f.rel)) {
			continue;
		}
		let shown = stmts.len().min(MAX_IMPORTS_PER_FILE);
		let mut lines = vec![format!("{}: {} import(s)", f.rel, stmts.len())];
		for (ln, txt) in &stmts[..shown] {
			lines.push(clip_line(&format!("  {}#{}|{}", ln, line_hash(txt), txt)));
		}
		if stmts.len() > shown {
			lines.push(format!("  (+{} more import(s))", stmts.len() - shown));
		}
		out.push(Entry { lines });
	}
	out
}

fn module_map_entries(files: &[FileData<'_>], keys: &mut HashSet<String>) -> Vec<Entry> {
	let mut out = Vec::new();
	for f in files {
		let mods: Vec<&Decl> = f
			.decls
			.iter()
			.filter(|d| is_mod_decl(&d.signature))
			.collect();
		if mods.is_empty() {
			continue;
		}
		if !keys.insert(format!("mods:{}", f.rel)) {
			continue;
		}
		let shown = mods.len().min(MAX_MODS_PER_FILE);
		let names: Vec<String> = mods[..shown]
			.iter()
			.map(|d| {
				let name =
					extract_primary_name(&d.signature).unwrap_or_else(|| d.signature.clone());
				format!("{name}@{}", d.start_line)
			})
			.collect();
		let mut lines = vec![clip_line(&format!(
			"{}: {} module(s): [{}]",
			f.rel,
			mods.len(),
			names.join(", ")
		))];
		if mods.len() > shown {
			lines.push(format!("  (+{} more module(s))", mods.len() - shown));
		}
		out.push(Entry { lines });
	}
	out
}
