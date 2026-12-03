//! Deterministic, budgeted code-context aggregation (`code_context`).
//!
//! Resolves `symbols` and/or sandboxed `paths` into one compact, deterministic text digest —
//! definitions (body-free signatures or bounded bodies), imports, module map, references,
//! heuristic call sites, and nearby related tests — grouped by file with per-file content
//! revision IDs and a query fingerprint.
//!
//! Guarantees:
//! - **Read-only & sandboxed**: every path resolves through
//!   [`super::workspace::resolve_workspace_path`] (root containment, task read scope, secret
//!   blocking); workspace-wide symbol search additionally checks the task read scope up front.
//! - **Budgeted**: `token_budget` (default 4000, clamped to 256..=16000) bounds the response by
//!   UTF-8 bytes (`4x`), characters (`4x`), and an approximate token estimate simultaneously, so
//!   output can never overflow even with pathological multi-byte or very long lines (each line
//!   is clipped UTF-8-safely at 150 chars at plan-build time).
//! - **Resumable**: overflowing plans are sliced deterministically; the trailing `continue:`
//!   line carries an opaque cursor (`ccx1.<query_fp>.<plan_fp>.<offset>`) binding the normalized
//!   query fingerprint and the content-plan fingerprint. Re-sending the identical args with
//!   `continuation` resumes at the exact next line — no duplicated or skipped content — and
//!   stale/mismatched cursors fail with actionable errors instead of silently drifting.

use std::{
	collections::HashSet,
	fs,
	path::{Path, PathBuf},
};

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	outline::{
		collect_code_outline, extract_primary_name, find_ident_offsets, rust_code_byte_ranges,
	},
	workspace::{
		IGNORED_DIRS, MAX_TOOL_FILE_BYTES, content_revision, display_relative,
		ensure_workspace_read_allowed, fnv1a64, is_secret_path, line_hash, read_bounded_utf8,
		resolve_workspace_path, split_file_lines, workspace_root,
	},
};
use crate::loop_v1::paths::CanonicalizeExt;

/// Opaque continuation cursor prefix (format: `ccx1.<query_fp>.<plan_fp>.<offset>`).
const CURSOR_PREFIX: &str = "ccx1";
const DEFAULT_TOKEN_BUDGET: usize = 4000;
const MIN_TOKEN_BUDGET: usize = 256;
const MAX_TOKEN_BUDGET: usize = 16000;
/// Approximate bytes (and chars) accounted per token for the hard output caps.
const CHARS_PER_TOKEN: usize = 4;
/// Byte/char/token headroom reserved for the footer (omitted summary + `continue:` cursor).
const FOOTER_RESERVE_BYTES: usize = 320;
const FOOTER_RESERVE_CHARS: usize = 320;
const FOOTER_RESERVE_TOKENS: usize = 80;
/// Maximum rendered characters per output line before UTF-8-safe clipping.
const MAX_LINE_CHARS: usize = 150;
const MAX_SYMBOLS: usize = 12;
const MAX_PATHS: usize = 12;
/// Maximum outline-parsed files participating in one plan.
const MAX_SCOPE_FILES: usize = 32;
/// Maximum candidate `.rs` files collected by a directory walk.
const MAX_WALK_FILES: usize = 300;
/// Maximum candidate `.rs` files examined during a walk before bailing out.
const MAX_WALK_SCAN: usize = 600;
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

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CodeContextArgs {
	/// Symbol names or `Type::method` paths to resolve (at least one of `symbols`/`paths`).
	#[serde(default)]
	pub symbols: Option<Vec<String>>,
	/// Workspace files or directories scoping the context (sandbox-resolved).
	#[serde(default)]
	pub paths: Option<Vec<String>>,
	/// Sections to include: definitions only by default; imports/module_map are explicit opt-in.
	#[serde(default)]
	pub include: Option<Vec<String>>,
	/// Approximate output token budget (default 4000, clamped to 256..=16000).
	#[serde(default)]
	pub token_budget: Option<usize>,
	/// Definition rendering detail: `signatures` (body-free, default) or `full` (bounded bodies).
	#[serde(default)]
	pub detail: Option<String>,
	/// Opaque cursor from a prior result's `continue:` line (re-send with identical query args).
	#[serde(default)]
	pub continuation: Option<String>,
}

/// Deterministic, budgeted code-context aggregation tool.
pub struct CodeContext;

impl rig::tool::Tool for CodeContext {
	const NAME: &'static str = "code_context";
	type Error = ToolExecutionError;
	type Args = CodeContextArgs;
	type Output = String;

	fn description(&self) -> String {
		"Deterministic, budgeted code context for symbols/paths. Defaults to body-free definitions only (narrow); pass `include: ['imports','module_map']` for broad paths-only exploration, or references/calls/tests for usage context. Grouped by file with per-file revision IDs and opaque continuation cursors. Read-only; never invokes Cargo or an LLM."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"symbols": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Symbol names or 'Type::method' paths to resolve (at least one of `symbols`/`paths` required; max 12)"
				},
				"paths": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Workspace files or directories to scope the context to (sandbox-resolved; max 12)"
				},
				"include": {
					"type": "array",
					"items": {
						"type": "string",
						"enum": ["definition", "definitions", "references", "calls", "tests", "imports", "module_map"]
					},
					"description": "Sections to include (default: definitions only; imports and module_map are explicit opt-in — add them for broad paths-only exploration)"
				},
				"token_budget": {
					"type": "integer",
					"minimum": 256,
					"maximum": 16000,
					"description": "Approximate output token budget (default 4000, clamped to 256..=16000)"
				},
				"detail": {
					"type": "string",
					"enum": ["signatures", "full"],
					"description": "Definition rendering: body-free signatures (default) or bounded bodies"
				},
				"continuation": {
					"type": "string",
					"description": "Opaque cursor from a prior result's 'continue:' line; re-send with the identical query args to resume exactly where the previous slice stopped"
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		code_context_exec(args)
	}
}

/// Normalized, fingerprinted view of a `code_context` query.
#[derive(Debug, Clone)]
struct NormalizedQuery {
	symbols: Vec<String>,
	paths: Vec<String>,
	include: IncludeSet,
	detail: Detail,
	token_budget: usize,
	fingerprint: u64,
}

/// Requested output sections (default: definitions only; imports + module_map are opt-in).
#[derive(Debug, Clone, Copy)]
struct IncludeSet {
	definitions: bool,
	references: bool,
	calls: bool,
	tests: bool,
	imports: bool,
	module_map: bool,
}

impl IncludeSet {
	fn none() -> Self {
		Self {
			definitions: false,
			references: false,
			calls: false,
			tests: false,
			imports: false,
			module_map: false,
		}
	}

	fn default_set() -> Self {
		Self {
			definitions: true,
			..Self::none()
		}
	}

	/// Canonical section names in fixed render order.
	fn names(self) -> Vec<&'static str> {
		[
			(self.definitions, "definitions"),
			(self.references, "references"),
			(self.calls, "calls"),
			(self.tests, "tests"),
			(self.imports, "imports"),
			(self.module_map, "module_map"),
		]
		.iter()
		.filter(|(on, _)| *on)
		.map(|(_, name)| *name)
		.collect()
	}
}

/// Definition rendering detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Detail {
	Signatures,
	Full,
}

impl Detail {
	fn name(self) -> &'static str {
		match self {
			Self::Signatures => "signatures",
			Self::Full => "full",
		}
	}
}

/// Fully rendered, flattened plan plus cursor-validation metadata.
struct Plan {
	/// Flattened output lines (headers, section headings, entry lines) in deterministic order.
	lines: Vec<String>,
	sections: Vec<SectionMeta>,
	plan_fp: u64,
}

struct SectionMeta {
	name: &'static str,
	start: usize,
	end: usize,
	entries: usize,
}

/// One deduplicated render unit inside a section.
struct Entry {
	lines: Vec<String>,
}

/// Owned file content loaded from the sandboxed scope.
struct LoadedFile {
	rel: String,
	content: String,
}

struct Scope {
	loaded: Vec<LoadedFile>,
	notes: Vec<String>,
}

/// Outline-derived declaration (own copy so the outline item type stays internal to `outline`).
struct Decl {
	full_start_line: usize,
	start_line: usize,
	end_line: usize,
	depth: usize,
	attr_start_line: Option<usize>,
	signature: String,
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

pub(super) fn code_context_exec(args: CodeContextArgs) -> Result<String, ToolExecutionError> {
	let query = normalize_query(&args)?;
	let scope = load_scope(&query)?;
	let plan = build_plan(&query, &scope);

	let (start, continued) = match args
		.continuation
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
	{
		None => (0, false),
		Some(raw) => {
			let (cursor_qfp, cursor_plan_fp, offset) = parse_cursor(raw)?;
			if cursor_qfp != query.fingerprint {
				return Err(ToolExecutionError::other(format!(
					"continuation cursor '{raw}' was issued for query fingerprint \
{cursor_qfp:08x} but this call normalized to {:08x}: re-send the exact original \
`symbols`/`paths`/`include`/`detail`/`token_budget` args, or drop `continuation` to start a \
fresh query",
					query.fingerprint
				)));
			}
			if cursor_plan_fp != plan.plan_fp {
				return Err(ToolExecutionError::other(format!(
					"continuation cursor '{raw}' is stale: workspace content changed since it \
was issued (plan fingerprint {cursor_plan_fp:08x} vs current {:08x}); re-run the query \
without `continuation` for a fresh deterministic plan",
					plan.plan_fp
				)));
			}
			if offset > plan.lines.len() {
				return Err(ToolExecutionError::other(format!(
					"continuation offset {offset} is beyond the end of the plan ({} lines); \
the query is already complete — re-run without `continuation`",
					plan.lines.len()
				)));
			}
			if offset == plan.lines.len() {
				return Ok(format!(
					"code_context qfp={:08x}: continuation offset {offset} is at the end of \
the plan (query complete; re-run without `continuation` for a fresh copy)",
					query.fingerprint
				));
			}
			(offset, true)
		}
	};

	Ok(render_slice(&plan, &query, start, continued))
}

// ── Query normalization ──────────────────────────────────────────────────────

fn normalize_query(args: &CodeContextArgs) -> Result<NormalizedQuery, ToolExecutionError> {
	let symbols = normalize_list(args.symbols.as_deref(), MAX_SYMBOLS, "symbols")?;
	let paths = normalize_list(args.paths.as_deref(), MAX_PATHS, "paths")?;
	let include = parse_include(args.include.as_ref())?;
	let detail = parse_detail(args.detail.as_deref())?;
	let token_budget = args
		.token_budget
		.unwrap_or(DEFAULT_TOKEN_BUDGET)
		.clamp(MIN_TOKEN_BUDGET, MAX_TOKEN_BUDGET);

	if symbols.is_empty() && paths.is_empty() {
		return Err(ToolExecutionError::other(
			"provide at least one entry in `symbols` or `paths`; continuation cursors must be \
re-sent with the identical original query args",
		));
	}

	let canonical = format!(
		"v1|s={}|p={}|i={}|d={}|b={token_budget}",
		symbols.join(","),
		paths.join(","),
		include.names().join(","),
		detail.name(),
	);
	Ok(NormalizedQuery {
		symbols,
		paths,
		include,
		detail,
		token_budget,
		fingerprint: fnv1a64(canonical.as_bytes()),
	})
}

/// Trim, sort, and dedupe a raw arg list, rejecting oversized inputs with an actionable error.
fn normalize_list(
	raw: Option<&[String]>,
	cap: usize,
	field: &str,
) -> Result<Vec<String>, ToolExecutionError> {
	let mut out: Vec<String> = raw
		.unwrap_or(&[])
		.iter()
		.map(|s| s.trim().to_string())
		.filter(|s| !s.is_empty())
		.collect();
	if out.len() > cap {
		return Err(ToolExecutionError::other(format!(
			"too many `{field}` entries ({}, max {cap})",
			out.len()
		)));
	}
	out.sort();
	out.dedup();
	Ok(out)
}

fn parse_include(raw: Option<&Vec<String>>) -> Result<IncludeSet, ToolExecutionError> {
	let Some(list) = raw else {
		return Ok(IncludeSet::default_set());
	};
	if list.is_empty() {
		return Ok(IncludeSet::default_set());
	}
	let mut set = IncludeSet::none();
	for item in list {
		match item.trim().to_ascii_lowercase().as_str() {
			"definition" | "definitions" | "defs" => set.definitions = true,
			"references" | "refs" => set.references = true,
			"calls" | "call" => set.calls = true,
			"tests" | "test" => set.tests = true,
			"imports" | "import" => set.imports = true,
			"module_map" | "modulemap" | "module-map" | "modules" => set.module_map = true,
			other => {
				return Err(ToolExecutionError::other(format!(
					"unknown include section '{other}'; supported: definition(s), references, \
calls, tests, imports, module_map"
				)));
			}
		}
	}
	Ok(set)
}

fn parse_detail(raw: Option<&str>) -> Result<Detail, ToolExecutionError> {
	match raw
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.unwrap_or("signatures")
	{
		"signatures" => Ok(Detail::Signatures),
		"full" => Ok(Detail::Full),
		other => Err(ToolExecutionError::other(format!(
			"unknown detail '{other}'; supported: 'signatures', 'full'"
		))),
	}
}

// ── Cursor encoding ──────────────────────────────────────────────────────────

fn encode_cursor(query_fp: u64, plan_fp: u64, offset: usize) -> String {
	format!("{CURSOR_PREFIX}.{query_fp:08x}.{plan_fp:08x}.{offset}")
}

fn parse_cursor(raw: &str) -> Result<(u64, u64, usize), ToolExecutionError> {
	let parts: Vec<&str> = raw.split('.').collect();
	if parts.len() != 4 || parts[0] != CURSOR_PREFIX {
		return Err(ToolExecutionError::other(format!(
			"invalid continuation cursor '{raw}': expected \
'{CURSOR_PREFIX}.<query_fp>.<plan_fp>.<offset>' exactly as returned by the prior result's \
'continue:' line"
		)));
	}
	let qfp = u64::from_str_radix(parts[1], 16).map_err(|_| {
		ToolExecutionError::other(format!(
			"invalid query fingerprint '{}' in continuation cursor '{raw}'",
			parts[1]
		))
	})?;
	let plan_fp = u64::from_str_radix(parts[2], 16).map_err(|_| {
		ToolExecutionError::other(format!(
			"invalid plan fingerprint '{}' in continuation cursor '{raw}'",
			parts[2]
		))
	})?;
	let offset = parts[3].parse::<usize>().map_err(|_| {
		ToolExecutionError::other(format!(
			"invalid offset '{}' in continuation cursor '{raw}'",
			parts[3]
		))
	})?;
	Ok((qfp, plan_fp, offset))
}

// ── UTF-8-safe clipping (shared hash helpers live in `workspace`) ──────────

/// Clip `text` to at most `MAX_LINE_CHARS` characters (never splitting a UTF-8 code point),
/// appending an explicit omitted-count marker.
fn clip_line(text: &str) -> String {
	let n = text.chars().count();
	if n <= MAX_LINE_CHARS {
		return text.to_string();
	}
	let prefix: String = text.chars().take(MAX_LINE_CHARS).collect();
	format!("{prefix}… +{} chars", n - MAX_LINE_CHARS)
}

/// Clip `text` to at most `max` characters (UTF-8-safe), appending an ellipsis when truncated.
fn clip_chars(text: &str, max: usize) -> String {
	let n = text.chars().count();
	if n <= max {
		return text.to_string();
	}
	let mut out: String = text.chars().take(max).collect();
	out.push('…');
	out
}

/// Byte-bounded UTF-8-safe truncation used only by the defensive forward-progress path.
fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> String {
	if text.len() <= max_bytes {
		return text.to_string();
	}
	let mut end = max_bytes;
	while end > 0 && !text.is_char_boundary(end) {
		end -= 1;
	}
	let mut out = text[..end].to_string();
	out.push('…');
	out
}

// ── Scope loading (sandboxed, read-only) ─────────────────────────────────────

fn load_scope(q: &NormalizedQuery) -> Result<Scope, ToolExecutionError> {
	let mut candidates: Vec<PathBuf> = Vec::new();
	let mut visited: HashSet<PathBuf> = HashSet::new();
	let mut notes: Vec<String> = Vec::new();
	let mut walk_truncated = false;
	let mut scanned = 0usize;

	if q.paths.is_empty() {
		// Symbol-driven query: require workspace-wide read access up front so a scoped subagent
		// cannot silently exfiltrate out-of-scope files through a broad symbol sweep.
		let root = workspace_root();
		ensure_workspace_read_allowed(&root).map_err(|_| {
			ToolExecutionError::permission_denied(
				"workspace-wide symbol search is denied by the task read scope; pass explicit \
in-scope `paths` instead",
			)
		})?;
		if let Ok(canon) = root.canonicalize_plain() {
			visited.insert(canon);
		}
		walk_rs_files(
			&root,
			&mut visited,
			&mut candidates,
			MAX_WALK_FILES,
			&mut scanned,
			&mut walk_truncated,
		);
	} else {
		for raw in &q.paths {
			let resolved = resolve_workspace_path(raw)?;
			if resolved.is_file() {
				if is_rust_file(&resolved) {
					candidates.push(resolved);
				}
			} else if resolved.is_dir() {
				if let Ok(canon) = resolved.canonicalize_plain()
					&& !visited.insert(canon)
				{
					continue;
				}
				walk_rs_files(
					&resolved,
					&mut visited,
					&mut candidates,
					MAX_WALK_FILES,
					&mut scanned,
					&mut walk_truncated,
				);
			} else {
				return Err(ToolExecutionError::other(format!(
					"path '{}' does not exist (pass an existing file or directory)",
					display_relative(&resolved)
				)));
			}
		}
	}

	// Deterministic order + rel-based dedupe (explicit files may overlap walked directories).
	let mut pairs: Vec<(String, PathBuf)> = candidates
		.into_iter()
		.map(|p| (display_relative(&p), p))
		.collect();
	pairs.sort_by(|a, b| a.0.cmp(&b.0));
	pairs.dedup_by(|a, b| a.0 == b.0);

	let mut loaded: Vec<LoadedFile> = Vec::new();
	let mut scope_truncated = false;
	for (rel, path) in pairs {
		if loaded.len() >= MAX_SCOPE_FILES {
			scope_truncated = true;
			break;
		}
		if is_secret_path(&path) {
			continue;
		}
		let Ok(content) = read_bounded_utf8(&path, MAX_TOOL_FILE_BYTES) else {
			continue;
		};
		// Symbol-driven sweeps pre-filter to files mentioning any needle before outline parsing.
		if q.paths.is_empty()
			&& !q.symbols.is_empty()
			&& !mentions_any_symbol(&content, &q.symbols)
		{
			continue;
		}
		loaded.push(LoadedFile { rel, content });
	}

	if walk_truncated {
		notes.push(format!(
			"scope: walk truncated at {MAX_WALK_FILES} candidate file(s)"
		));
	}
	if scope_truncated {
		notes.push(format!(
			"scope: file set truncated at {MAX_SCOPE_FILES} file(s)"
		));
	}
	Ok(Scope { loaded, notes })
}

fn is_rust_file(path: &Path) -> bool {
	path.extension()
		.and_then(|e| e.to_str())
		.is_some_and(|e| e.eq_ignore_ascii_case("rs"))
}

fn mentions_any_symbol(content: &str, symbols: &[String]) -> bool {
	symbols.iter().any(|s| {
		let leaf = s.rsplit("::").next().unwrap_or(s);
		content.contains(s.as_str()) || content.contains(leaf)
	})
}

/// Deterministic (name-sorted) recursive `.rs` collector skipping ignored dirs, symlinks, and
/// secret paths. `truncated` is set when the walk hit the candidate cap.
fn walk_rs_files(
	dir: &Path,
	visited: &mut HashSet<PathBuf>,
	out: &mut Vec<PathBuf>,
	cap: usize,
	scanned: &mut usize,
	truncated: &mut bool,
) {
	if out.len() >= cap || *scanned >= MAX_WALK_SCAN {
		if out.len() >= cap {
			*truncated = true;
		}
		return;
	}
	let Ok(entries) = fs::read_dir(dir) else {
		return;
	};
	let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
	entries.sort_by_key(|e| e.file_name());

	for entry in entries {
		if out.len() >= cap {
			*truncated = true;
			return;
		}
		let Ok(ft) = entry.file_type() else {
			continue;
		};
		if ft.is_symlink() {
			continue;
		}
		let path = entry.path();
		if ft.is_dir() {
			let name = entry.file_name();
			if IGNORED_DIRS.contains(&name.to_string_lossy().as_ref()) {
				continue;
			}
			let Ok(canon) = path.canonicalize_plain() else {
				continue;
			};
			if !visited.insert(canon) {
				continue;
			}
			walk_rs_files(&path, visited, out, cap, scanned, truncated);
		} else if ft.is_file() && is_rust_file(&path) && !is_secret_path(&path) {
			*scanned += 1;
			out.push(path);
		}
	}
}

// ── Plan construction ─────────────────────────────────────────────────────────

fn build_plan(q: &NormalizedQuery, scope: &Scope) -> Plan {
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

// ── Rendering & budget enforcement ────────────────────────────────────────────

/// Render the plan slice starting at `start`, enforcing byte/char/approx-token caps with a
/// reserved footer, and emit either a `continue:` cursor or an end-of-results marker.
fn render_slice(plan: &Plan, q: &NormalizedQuery, start: usize, continued: bool) -> String {
	let budget = q.token_budget;
	let hard_cap = budget.saturating_mul(CHARS_PER_TOKEN);
	let byte_cap = hard_cap.saturating_sub(FOOTER_RESERVE_BYTES);
	let char_cap = hard_cap.saturating_sub(FOOTER_RESERVE_CHARS);
	let token_cap = budget.saturating_sub(FOOTER_RESERVE_TOKENS);

	let mut bytes = 0usize;
	let mut chars = 0usize;
	let mut tokens = 0usize;
	let mut idx = start;
	let mut forced: Option<String> = None;

	while idx < plan.lines.len() {
		let line = plan.lines[idx].as_str();
		let lb = line.len();
		let lc = line.chars().count();
		let lt = lc.div_ceil(4);
		if bytes + lb + 1 > byte_cap || chars + lc + 1 > char_cap || tokens + lt > token_cap {
			if idx == start {
				// Defensive forward-progress guarantee (unreachable given MAX_LINE_CHARS and
				// the minimum 256-token budget): emit a byte-safe truncated prefix and skip on.
				let fl = truncate_utf8_bytes(line, byte_cap.saturating_sub(bytes + 1));
				bytes += fl.len() + 1;
				tokens += fl.chars().count().div_ceil(4);
				forced = Some(fl);
				idx += 1;
			}
			break;
		}
		bytes += lb + 1;
		chars += lc + 1;
		tokens += lt;
		idx += 1;
	}

	let mut out = String::new();
	if let Some(f) = &forced {
		out.push_str(f);
		out.push('\n');
	} else {
		for l in &plan.lines[start..idx] {
			out.push_str(l);
			out.push('\n');
		}
	}

	if continued {
		out.push_str(&format!(
			"code_context qfp={:08x} (slice from offset {start})\n",
			q.fingerprint
		));
	}
	if idx < plan.lines.len() {
		let parts: Vec<String> = plan
			.sections
			.iter()
			.filter_map(|s| {
				if idx < s.end {
					Some(format!("{} {}", s.name, s.end - idx.max(s.start)))
				} else {
					None
				}
			})
			.collect();
		let omitted = if parts.is_empty() {
			format!("{} further line(s)", plan.lines.len() - idx)
		} else {
			parts.join(", ")
		};
		out.push_str(&format!(
			"omitted: {omitted} (≈{tokens}/{budget} tokens used)\n"
		));
		out.push_str(&format!(
			"continue: {} (re-send the identical query args with `continuation` set to this \
cursor)\n",
			encode_cursor(q.fingerprint, plan.plan_fp, idx)
		));
	} else {
		out.push_str(&format!(
			"[end of results: ≈{tokens}/{budget} tokens, {bytes} bytes]\n"
		));
	}
	if out.ends_with('\n') {
		out.pop();
	}

	debug_assert!(out.len() <= hard_cap, "byte cap violated");
	debug_assert!(out.chars().count() <= hard_cap, "char cap violated");
	out
}

#[cfg(test)]
mod tests {
	use super::{
		CodeContextArgs, Detail, IncludeSet, clip_line, code_context_exec, encode_cursor,
		normalize_query, parse_cursor, parse_detail, parse_include,
	};
	use crate::loop_v1::paths::CanonicalizeExt;
	use crate::loop_v1::tools::workspace::{
		SwarmTaskContext, TaskScope, content_revision, fnv1a64, with_task_workspace,
	};
	use std::{
		collections::HashSet,
		fs,
		path::{Path, PathBuf},
		sync::atomic::{AtomicU64, Ordering},
		time::{SystemTime, UNIX_EPOCH},
	};

	static NEXT_WS_ID: AtomicU64 = AtomicU64::new(1);

	/// RAII temp workspace (outside the host checkout) removed on drop.
	struct TempWs(PathBuf);

	impl TempWs {
		fn new(tag: &str) -> Self {
			let nanos = SystemTime::now()
				.duration_since(UNIX_EPOCH)
				.expect("clock")
				.as_nanos();
			let id = NEXT_WS_ID.fetch_add(1, Ordering::Relaxed);
			let dir = std::env::temp_dir().join(format!(
				"ccx_{tag}_{}_{}_{id}",
				std::process::id(),
				nanos
			));
			fs::create_dir_all(&dir).expect("create temp workspace");
			TempWs(dir)
		}

		fn write(&self, rel: &str, content: &str) {
			let p = self.0.join(rel);
			fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
			fs::write(p, content).expect("write fixture");
		}

		fn path(&self) -> &Path {
			&self.0
		}
	}

	impl Drop for TempWs {
		fn drop(&mut self) {
			let _ = fs::remove_dir_all(&self.0);
		}
	}

	fn args_with(
		symbols: &[&str],
		paths: &[&str],
		include: &[&str],
		detail: Option<&str>,
		budget: Option<usize>,
		continuation: Option<String>,
	) -> CodeContextArgs {
		CodeContextArgs {
			symbols: (!symbols.is_empty())
				.then(|| symbols.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
			paths: (!paths.is_empty())
				.then(|| paths.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
			include: (!include.is_empty())
				.then(|| include.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
			token_budget: budget,
			detail: detail.map(str::to_string),
			continuation,
		}
	}

	fn cursor_of(out: &str) -> Option<String> {
		out.lines()
			.find_map(|l| l.strip_prefix("continue: "))
			.map(|rest| rest.split(' ').next().unwrap_or("").to_string())
	}

	fn cursor_offset(cursor: &str) -> usize {
		cursor.rsplit('.').next().unwrap().parse().unwrap()
	}

	fn qfp_of(out: &str) -> String {
		let idx = out.find("qfp=").expect("header has qfp") + 4;
		out[idx..idx + 8].to_string()
	}

	const META_PREFIXES: [&str; 9] = [
		"code_context",
		"symbols:",
		"paths:",
		"files",
		"scope:",
		"## ",
		"omitted:",
		"continue:",
		"[end of results",
	];

	fn body_lines_of(out: &str) -> Vec<String> {
		out.lines()
			.filter(|l| !META_PREFIXES.iter().any(|p| l.starts_with(p)))
			.map(str::to_string)
			.collect()
	}

	const FIXTURE_MAIN: &str = "\
use std::fmt;
use std::collections::HashSet;

pub mod alpha;
pub mod beta;

pub struct Widget {
\tpub size: u32,
}

impl Widget {
\tpub fn new(size: u32) -> Widget {
\t\tWidget { size }
\t}
}

pub fn widget_label(w: &Widget) -> String {
\tformat!(\"widget-{}\", w.size)
}

pub fn use_widgets() -> u32 {
\tlet w = Widget::new(3);
\tlet label = widget_label(&w);
\tlet _ = label;
\tw.size
}

#[test]
fn widget_new_test() {
\tlet w = Widget::new(7);
\tassert_eq!(w.size, 7);
}

#[test]
fn unrelated_thing_test() {
\tassert_eq!(1 + 1, 2);
}
";

	const FIXTURE_ALPHA: &str = "\
pub fn alpha_value(x: u32) -> u32 {
\tx + 1
}

pub fn call_alpha() -> u32 {
\talpha_value(2) + alpha_value(3)
}
";

	fn seeded_ws(tag: &str) -> TempWs {
		let ws = TempWs::new(tag);
		ws.write("src/lib.rs", FIXTURE_MAIN);
		ws.write("src/alpha.rs", FIXTURE_ALPHA);
		ws
	}

	#[test]
	fn include_detail_and_fingerprint_parsing() {
		assert_eq!(parse_detail(None).unwrap(), Detail::Signatures);
		assert_eq!(parse_detail(Some("full")).unwrap(), Detail::Full);
		assert!(parse_detail(Some("medium")).is_err());

		let defaults = parse_include(None).unwrap();
		assert_eq!(defaults.names(), vec!["definitions"]);
		let all = parse_include(Some(
			&["Definition", "refs", "CALLS", "tests", "import", "modules"]
				.iter()
				.map(|s| s.to_string())
				.collect::<Vec<_>>(),
		))
		.unwrap();
		assert_eq!(
			all.names(),
			vec![
				"definitions",
				"references",
				"calls",
				"tests",
				"imports",
				"module_map"
			]
		);
		let bogus = vec!["bogus".to_string()];
		assert!(parse_include(Some(&bogus)).is_err());
		assert_eq!(IncludeSet::none().names(), Vec::<&str>::new());
		assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
		assert_eq!(content_revision("hello"), content_revision("hello"));
		assert_ne!(content_revision("hello"), content_revision("world"));
		assert!(clip_line(&"x".repeat(400)).contains("… +"));
		assert_eq!(clip_line("short").as_str(), "short");

		// Cursor encode/parse round-trip and validation errors.
		assert_eq!(
			parse_cursor(&encode_cursor(0x0a1b_2c3d, 0x4e5f_6071, 42)).unwrap(),
			(0x0a1b_2c3d, 0x4e5f_6071, 42)
		);
		assert!(parse_cursor("garbage").is_err());
		assert!(parse_cursor("ccx1.zz.aa.1").is_err());
		assert!(parse_cursor("ccx1.0a1b2c3d.4e5f6071.not_a_number").is_err());

		// Normalized fingerprints are order-insensitive but content-sensitive.
		let a = CodeContextArgs {
			symbols: Some(vec!["Widget".into(), "alpha_value".into()]),
			..Default::default()
		};
		let b = CodeContextArgs {
			symbols: Some(vec!["alpha_value".into(), "Widget".into()]),
			..Default::default()
		};
		assert_eq!(
			normalize_query(&a).unwrap().fingerprint,
			normalize_query(&b).unwrap().fingerprint
		);
		let fp_b = normalize_query(&b).unwrap().fingerprint;
		let mut c = b.clone();
		c.detail = Some("full".into());
		assert_ne!(normalize_query(&c).unwrap().fingerprint, fp_b);
		let mut d = b.clone();
		d.token_budget = Some(999);
		assert_ne!(normalize_query(&d).unwrap().fingerprint, fp_b);
	}

	#[tokio::test]
	async fn defaults_are_definitions_only_but_keep_module_context() {
		let ws = seeded_ws("defaults");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let out =
				code_context_exec(args_with(&[], &["src/lib.rs"], &[], None, None, None))
					.unwrap();
			assert!(out.contains("sections=definitions"));
			assert!(out.contains("## definitions"));
			// Narrow default: imports/module_map/usage are explicit opt-in only.
			assert!(!out.contains("sections=definitions,imports,module_map"));
			assert!(!out.contains("## imports"));
			assert!(!out.contains("## module_map"));
			assert!(!out.contains("## references"));
			assert!(!out.contains("## calls"));
			assert!(!out.contains("use std::fmt;"));
			assert!(!out.contains("alpha@"));
			// Broad paths-only exploration still surfaces structure + module declarations.
			assert!(out.contains("src/lib.rs@"));
			assert!(out.contains("pub mod alpha"));
			assert!(out.contains("pub fn widget_label"));
			// signatures detail: declaration present, body absent
			assert!(!out.contains("widget-{}"));

			let broad = code_context_exec(args_with(
				&[],
				&["src/lib.rs"],
				&["definitions", "imports", "module_map"],
				None,
				None,
				None,
			))
			.unwrap();
			assert!(broad.contains("sections=definitions,imports,module_map"));
			assert!(broad.contains("## imports"));
			assert!(broad.contains("use std::fmt;"));
			assert!(broad.contains("## module_map"));
			assert!(broad.contains("alpha@"));
			println!(
				"code_context default reduction: default={}B broad={}B",
				out.len(),
				broad.len()
			);
			assert!(out.len() < broad.len());
		})
		.await;
	}

	#[tokio::test]
	async fn signatures_vs_full_detail_bodies() {
		let ws = seeded_ws("detail");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let sig = code_context_exec(args_with(
				&["Widget::new"],
				&["src"],
				&["definitions"],
				None,
				None,
				None,
			))
			.unwrap();
			assert!(sig.contains("pub fn new(size: u32) -> Widget"));
			assert!(!sig.contains("Widget { size }"));
			assert!(!sig.contains("pub struct Widget"));

			let full = code_context_exec(args_with(
				&["Widget::new"],
				&["src"],
				&["definitions"],
				Some("full"),
				None,
				None,
			))
			.unwrap();
			assert!(full.contains("pub fn new(size: u32) -> Widget"));
			assert!(full.contains("Widget { size }"));
			assert!(full.len() > sig.len());
		})
		.await;
	}

	#[tokio::test]
	async fn references_calls_and_related_tests_sections() {
		let ws = seeded_ws("sections");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let out = code_context_exec(args_with(
				&["alpha_value"],
				&["src"],
				&["references", "calls", "tests", "definitions"],
				None,
				None,
				None,
			))
			.unwrap();
			assert!(out.contains("## references"));
			assert!(out.contains("'alpha_value' at 1 reference line(s)"));
			assert!(out.contains("## calls"));
			assert!(out.contains("'alpha_value' at 1 call site(s)"));
			assert!(out.contains("alpha_value(2)"));
			// No test function relates to `alpha_value`.
			assert!(out.contains("(no related test functions found in scope)"));

			let widget = code_context_exec(args_with(
				&["Widget"],
				&["src"],
				&["tests"],
				None,
				None,
				None,
			))
			.unwrap();
			assert!(widget.contains("widget_new_test"));
			assert!(!widget.contains("unrelated_thing_test"));
		})
		.await;
	}

	#[tokio::test]
	async fn budget_clamp_never_overflow_and_deterministic_continuation() {
		let ws = TempWs::new("budget");
		let mut big = String::from("use std::fmt;\n");
		for i in 0..8 {
			big.push_str(&format!(
				"pub fn big_fn_{i}(x: u32, pad: u32) -> u32 {{\n\tlet y = x + {i};\n\tlet z = \
y * pad;\n\tz + {i}\n}}\n"
			));
		}
		ws.write("src/big.rs", &big);
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			// Budget clamps to the 256-token minimum.
			let out = code_context_exec(args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				None,
				Some(50),
				None,
			))
			.unwrap();
			assert!(out.contains("budget=256"));

			// Multi-slice walk: every slice within caps, cursors strictly advance, no duplicate
			// content, and the union eventually covers every declaration.
			let mut args = args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				Some("full"),
				Some(256),
				None,
			);
			let mut seen: HashSet<String> = HashSet::new();
			let mut last_offset = 0usize;
			let mut slices = 0usize;
			let mut joined = String::new();
			loop {
				slices += 1;
				assert!(slices <= 60, "continuation did not terminate");
				let out = code_context_exec(args.clone()).unwrap();
				assert!(out.len() <= 1024, "byte cap exceeded: {}", out.len());
				assert!(out.chars().count() <= 1024);
				for l in body_lines_of(&out) {
					assert!(
						seen.insert(l.clone()),
						"duplicate content line across slices: {l}"
					);
				}
				joined.push_str(&out);
				joined.push('\n');
				match cursor_of(&out) {
					Some(cursor) => {
						let off = cursor_offset(&cursor);
						assert!(off > last_offset, "cursor must strictly advance");
						last_offset = off;
						args.continuation = Some(cursor);
					}
					None => {
						assert!(out.contains("[end of results"));
						break;
					}
				}
			}
			assert!(slices >= 2, "fixture should span multiple slices");
			for i in 0..8 {
				assert!(joined.contains(&format!("pub fn big_fn_{i}(")));
				assert!(joined.contains(&format!("let y = x + {i};")));
			}
		})
		.await;
	}

	#[tokio::test]
	async fn invalid_query_args_return_actionable_errors() {
		let ws = seeded_ws("invalid");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let err = code_context_exec(CodeContextArgs::default()).unwrap_err();
			assert!(err.to_string().contains("`symbols` or `paths`"));

			let err = code_context_exec(args_with(
				&["Widget"],
				&["src/lib.rs"],
				&["bogus"],
				None,
				None,
				None,
			))
			.unwrap_err();
			assert!(err.to_string().contains("unknown include section 'bogus'"));

			let err = code_context_exec(args_with(
				&["Widget"],
				&["src/lib.rs"],
				&[],
				Some("medium"),
				None,
				None,
			))
			.unwrap_err();
			assert!(err.to_string().contains("unknown detail 'medium'"));

			let many: Vec<String> = (0..13).map(|i| format!("s{i}")).collect();
			let err = code_context_exec(CodeContextArgs {
				symbols: Some(many),
				..Default::default()
			})
			.unwrap_err();
			assert!(err.to_string().contains("too many `symbols` entries"));

			// Clamping is not an error.
			let out = code_context_exec(args_with(
				&[],
				&["src/lib.rs"],
				&["imports"],
				None,
				Some(999_999),
				None,
			))
			.unwrap();
			assert!(out.contains("budget=16000"));
		})
		.await;
	}

	#[tokio::test]
	async fn cursor_validation_errors_are_actionable() {
		let ws = TempWs::new("cursor");
		let mut big = String::new();
		for i in 0..8 {
			big.push_str(&format!(
				"pub fn cursor_fn_{i}(x: u32, pad: u32) -> u32 {{\n\tlet y = x + {i};\n\tlet z = \
y * pad;\n\tz + {i}\n}}\n"
			));
		}
		ws.write("src/big.rs", &big);
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let args = args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				Some("full"),
				Some(256),
				None,
			);
			let out = code_context_exec(args.clone()).unwrap();
			let cursor = cursor_of(&out).expect("multi-slice fixture yields a cursor");

			let garbage = code_context_exec(args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				Some("full"),
				Some(256),
				Some("garbage".to_string()),
			))
			.unwrap_err();
			assert!(
				garbage
					.to_string()
					.contains("invalid continuation cursor 'garbage'")
			);

			// Same cursor, different normalized query → fingerprint mismatch.
			let mismatch = code_context_exec(args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				Some("signatures"),
				Some(256),
				Some(cursor.clone()),
			))
			.unwrap_err();
			assert!(mismatch.to_string().contains("query fingerprint"));

			// Workspace content changed under the cursor → stale plan fingerprint.
			ws.write("src/big.rs", &format!("{big}pub fn late_addition() {{}}\n"));
			let stale = code_context_exec(args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				Some("full"),
				Some(256),
				Some(cursor.clone()),
			))
			.unwrap_err();
			assert!(stale.to_string().contains("changed"));

			// Valid fingerprints but offset beyond the plan end.
			ws.write("src/big.rs", &big);
			let parts: Vec<&str> = cursor.split('.').collect();
			let beyond = format!("{}.{}.{}.99999", parts[0], parts[1], parts[2]);
			let err = code_context_exec(args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				Some("full"),
				Some(256),
				Some(beyond),
			))
			.unwrap_err();
			assert!(err.to_string().contains("beyond the end"));
		})
		.await;
	}

	#[tokio::test]
	async fn path_scope_and_secret_sandbox_enforcement() {
		let ws = TempWs::new("scope");
		ws.write("allowed/a.rs", "pub fn in_scope() {}\n");
		ws.write("denied/b.rs", "pub fn out_of_scope() {}\n");
		ws.write(".env", "SECRET_TOKEN=1\n");
		let canonical = ws.path().canonicalize_plain().unwrap();
		let scope = TaskScope::try_for_workspace(&canonical, ["allowed/**"], ["allowed"])
			.expect("valid scope");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(canonical)
			.with_scope(scope);
		with_task_workspace(ctx, async {
			let out = code_context_exec(args_with(&[], &["allowed"], &[], None, None, None))
				.unwrap();
			assert!(out.contains("in_scope"));

			let err =
				code_context_exec(args_with(&[], &["denied/b.rs"], &[], None, None, None))
					.unwrap_err();
			assert!(err.to_string().contains("task scope"));

			let err = code_context_exec(args_with(&["in_scope"], &[], &[], None, None, None))
				.unwrap_err();
			assert!(err.to_string().contains("task read scope"));

			let err =
				code_context_exec(args_with(&[], &["../outside.rs"], &[], None, None, None))
					.unwrap_err();
			let msg = err.to_string().to_lowercase();
			assert!(msg.contains("outside workspace") || msg.contains("escapes"));

			let err = code_context_exec(args_with(&[], &[".env"], &[], None, None, None))
				.unwrap_err();
			assert!(err.to_string().contains("credential"));
		})
		.await;
	}

	#[tokio::test]
	async fn dedupes_repeated_symbols_paths_and_groups_by_file() {
		let ws = seeded_ws("dedup");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let out = code_context_exec(args_with(
				&["Widget", "Widget"],
				&["src/lib.rs", "src/lib.rs", "src"],
				&["definitions", "references", "imports"],
				None,
				None,
				None,
			))
			.unwrap();
			// Repeated symbol + overlapping paths resolve to a single definition entry each.
			assert!(out.contains("## definitions (2 entries)"));
			assert_eq!(out.matches("pub struct Widget").count(), 1);
			assert_eq!(out.matches("impl Widget").count(), 1);
			assert_eq!(out.matches("src/lib.rs@").count(), 1);
			// References are grouped once per file.
			assert_eq!(out.matches("'Widget' at").count(), 1);
			assert_eq!(out.matches("## references (1 entries)").count(), 1);
			assert_eq!(out.matches("## imports (1 entries)").count(), 1);
		})
		.await;
	}

	#[tokio::test]
	async fn missing_symbol_and_non_rust_scope_notes() {
		let ws = seeded_ws("missing");
		ws.write("README.md", "docs only\n");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let out =
				code_context_exec(args_with(&["does_not_exist"], &[], &[], None, None, None))
					.unwrap();
			assert!(out.contains("(0 definitions found for 'does_not_exist' in scope)"));
			assert!(out.contains("files: (no Rust source files in scope)"));

			let out = code_context_exec(args_with(&[], &["README.md"], &[], None, None, None))
				.unwrap();
			assert!(out.contains("files: (no Rust source files in scope)"));
		})
		.await;
	}

	#[tokio::test]
	async fn reordered_args_share_fingerprint_and_continuation() {
		let ws = seeded_ws("reorder");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let a = args_with(
				&["Widget", "alpha_value"],
				&["src"],
				&["definitions"],
				Some("full"),
				Some(256),
				None,
			);
			let b = args_with(
				&["alpha_value", "Widget"],
				&["src"],
				&["definitions"],
				Some("full"),
				Some(256),
				None,
			);
			let out_a = code_context_exec(a).unwrap();
			let out_b = code_context_exec(b.clone()).unwrap();
			assert_eq!(qfp_of(&out_a), qfp_of(&out_b));

			let cursor = cursor_of(&out_a);
			if let Some(cursor) = cursor {
				let resumed = code_context_exec(CodeContextArgs {
					continuation: Some(cursor),
					..b
				})
				.unwrap();
				assert!(resumed.contains("(slice from offset"));
				// Continuations never duplicate prior slice content.
				let first_body: HashSet<String> = body_lines_of(&out_a).into_iter().collect();
				for l in body_lines_of(&resumed) {
					assert!(!first_body.contains(&l), "continuation duplicated: {l}");
				}
			}
		})
		.await;
	}

	#[tokio::test]
	async fn utf8_long_line_safety_under_min_budget() {
		let ws = TempWs::new("utf8");
		let crabs = "🦀".repeat(200);
		let long_a = "A".repeat(400);
		let cjk = "配置说明文字".repeat(60);
		ws.write(
			"src/u.rs",
			&format!(
				"pub fn unicode_marker() -> String {{\n\tlet s = \"{crabs}\";\n\tlet t = \
\"{long_a}\";\n\tlet c = \"{cjk}\";\n\tformat!(\"{{s}}{{t}}{{c}}\")\n}}\n"
			),
		);
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			// Walk all continuation slices under the 256-token minimum: every slice stays within
			// byte/char caps and clips lines UTF-8-safely; the union retains multi-byte content.
			let mut args = args_with(
				&[],
				&["src/u.rs"],
				&["definitions"],
				Some("full"),
				Some(256),
				None,
			);
			let mut joined = String::new();
			let mut slices = 0usize;
			loop {
				slices += 1;
				assert!(slices <= 20, "continuation did not terminate");
				let out = code_context_exec(args.clone()).unwrap();
				assert!(out.len() <= 1024, "byte cap exceeded: {}", out.len());
				assert!(out.chars().count() <= 1024);
				for l in out.lines() {
					assert!(l.chars().count() <= 175, "line not clipped: {l:?}");
				}
				joined.push_str(&out);
				joined.push('\n');
				match cursor_of(&out) {
					Some(cursor) => args.continuation = Some(cursor),
					None => {
						assert!(out.contains("[end of results"));
						break;
					}
				}
			}
			assert!(
				slices >= 2,
				"multi-byte fixture should span multiple slices"
			);
			assert!(joined.contains("unicode_marker"));
			assert!(
				joined.contains('…'),
				"clipped lines must carry an omitted marker"
			);
			assert!(joined.contains("🦀"));
			assert!(joined.contains("配置说明文字"));
		})
		.await;
	}
}
