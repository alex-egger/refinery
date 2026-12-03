//! Read-only Cargo dependency & registry source inspector (`inspect_crate`).
//!
//! Submodules:
//! - [`metadata`]: `Arc`-cached per-workspace `cargo metadata` index, crate resolver, and sandboxed source walker.

mod metadata;

use metadata::{
	CargoMetaIndex, CrateEntry, collect_crate_rs_files, format_crate_list, load_cargo_meta,
	norm_crate_key, rel_to_crate, resolve_crate, resolve_crate_subpath,
};

use core::result::Result;
use std::fs;

use regex::RegexBuilder;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	outline::{collect_code_outline, extract_primary_name, match_code_symbol_spans},
	workspace::{has_nul_byte, split_file_lines},
};

const MAX_INLINE_SYMBOL_LINES: usize = 75;
const MAX_SYMBOL_MATCH_BLOCKS: usize = 12;

/// A deduplicated symbol hit awaiting ranked rendering.
/// `rank` 0 is an exact primary-name declaration, 1 a signature/substring match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SymbolMatch {
	rank: u8,
	query_idx: usize,
	file_idx: usize,
	lo: usize,
	hi: usize,
}
const DEFAULT_CRATE_READ_LINES: usize = 150;
const MAX_CRATE_GREP_MATCHES: usize = 50;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct InspectCrateArgs {
	#[serde(default, alias = "crate")]
	pub crate_name: Option<String>,
	#[serde(default)]
	pub symbol: Option<String>,
	#[serde(default)]
	pub pattern: Option<String>,
	#[serde(default, alias = "path")]
	pub file: Option<String>,
	#[serde(default)]
	pub start_line: Option<usize>,
	#[serde(default)]
	pub end_line: Option<usize>,
}

/// Read-only Cargo dependency API & source inspector.
pub struct InspectCrate;

impl rig::tool::Tool for InspectCrate {
	const NAME: &'static str = "inspect_crate";
	type Error = ToolExecutionError;
	type Args = InspectCrateArgs;
	type Output = String;

	fn description(&self) -> String {
		"Inspect Cargo dependencies: list crates, extract 'symbol' definitions, regex 'pattern' search, or read crate 'file'.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"crate_name": {
					"type": "string",
					"description": "Crate name (omit to list dependencies)"
				},
				"symbol": {
					"type": "string",
					"description": "Symbol to extract (e.g. 'Type::method')"
				},
				"pattern": {
					"type": "string",
					"description": "Regex pattern to search across crate sources"
				},
				"file": {
					"type": "string",
					"description": "Crate-relative file path"
				},
				"start_line": {
					"type": "integer",
					"minimum": 1,
					"description": "Start line"
				},
				"end_line": {
					"type": "integer",
					"minimum": 1,
					"description": "End line"
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		inspect_crate_sync(args)
	}
}

pub(super) fn inspect_crate_sync(
	args: InspectCrateArgs,
) -> Result<String, ToolExecutionError> {
	let index = load_cargo_meta()?;

	let Some(raw_crate) = args
		.crate_name
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
	else {
		return Ok(format_crate_list(index.as_ref()));
	};

	let entry = resolve_crate(index.as_ref(), raw_crate)?;

	if let Some(sym_raw) = args
		.symbol
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
	{
		return search_crate_symbols_with_reexports(
			index.as_ref(),
			entry,
			sym_raw,
			args.file.as_deref(),
		);
	}

	if let Some(pat) = args
		.pattern
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
	{
		return grep_crate_sources(entry, pat, args.file.as_deref());
	}

	if let Some(rel_file) = args
		.file
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
	{
		return read_or_list_crate_path(entry, rel_file, args.start_line, args.end_line);
	}

	outline_crate_entry(entry)
}

fn search_crate_symbols_with_reexports(
	index: &CargoMetaIndex,
	entry: &CrateEntry,
	raw_queries: &str,
	scope: Option<&str>,
) -> Result<String, ToolExecutionError> {
	if let Ok(res) = search_crate_symbols(entry, raw_queries, scope) {
		return Ok(res);
	}
	if scope.is_some() {
		return search_crate_symbols(entry, raw_queries, scope);
	}

	let mut sub_outputs = Vec::new();
	for reexp_name in extract_reexported_crates(entry) {
		if let Ok(sub_entry) = resolve_crate(index, &reexp_name)
			&& sub_entry.root_dir != entry.root_dir
			&& let Ok(found) = search_crate_symbols(sub_entry, raw_queries, None)
		{
			sub_outputs.push(format!("[via {} re-export]\n{found}", entry.name));
		}
	}
	if !sub_outputs.is_empty() {
		return Ok(sub_outputs.join("\n\n"));
	}

	search_crate_symbols(entry, raw_queries, None)
}

fn extract_reexported_crates(entry: &CrateEntry) -> Vec<String> {
	let Ok(raw) = fs::read_to_string(&entry.entry_src) else {
		return Vec::new();
	};
	let mut crates = Vec::new();
	for line in raw.lines() {
		let trimmed = line.trim();
		let Some(rest) = trimmed.strip_prefix("pub use ") else {
			continue;
		};
		let ident: String = rest
			.trim_start()
			.chars()
			.take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
			.collect();
		if !ident.is_empty()
			&& !matches!(
				ident.as_str(),
				"crate" | "self" | "super" | "std" | "core" | "alloc"
			)
			&& !crates.contains(&ident)
		{
			crates.push(ident);
		}
	}
	crates
}

fn search_crate_symbols(
	entry: &CrateEntry,
	raw_queries: &str,
	scope: Option<&str>,
) -> Result<String, ToolExecutionError> {
	let queries: Vec<&str> = raw_queries
		.split(',')
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.collect();
	if queries.is_empty() {
		return Err(ToolExecutionError::other("`symbol` query cannot be empty"));
	}

	let files = collect_crate_rs_files(entry, scope)?;
	let mut matches: Vec<SymbolMatch> = Vec::new();

	for (file_idx, path) in files.iter().enumerate() {
		let Ok(bytes) = fs::read(path) else {
			continue;
		};
		if has_nul_byte(&bytes) {
			continue;
		}
		let Ok(raw) = String::from_utf8(bytes) else {
			continue;
		};
		let split = split_file_lines(&raw);
		if split.lines.is_empty() {
			continue;
		}
		let (_, items) = collect_code_outline(&split.lines, 4);
		if items.is_empty() {
			continue;
		}

		for (query_idx, &q) in queries.iter().enumerate() {
			for (lo, hi) in match_code_symbol_spans(&items, q) {
				let is_exact = items.iter().any(|it| {
					it.full_start_line == lo
						&& it.end_line == hi
						&& (extract_primary_name(&it.signature).is_some_and(|name| name == q)
							|| it.signature == q)
				});
				let rank = if is_exact { 0 } else { 1 };
				if let Some(existing) = matches
					.iter_mut()
					.find(|m| m.file_idx == file_idx && m.lo == lo && m.hi == hi)
				{
					// Keep the strongest (exact, earliest query) attribution for a shared span.
					if (rank, query_idx) < (existing.rank, existing.query_idx) {
						existing.rank = rank;
						existing.query_idx = query_idx;
					}
				} else {
					matches.push(SymbolMatch {
						rank,
						query_idx,
						file_idx,
						lo,
						hi,
					});
				}
			}
		}
	}

	// Rank *before* applying the block cap: exact primary-name declarations win
	// regardless of file/line order, then query slots are interleaved within a rank
	// so an early query cannot monopolise the budget.
	matches.sort_unstable_by_key(|m| (m.rank, m.query_idx, m.file_idx, m.lo, m.hi));
	let mut ranked: Vec<SymbolMatch> = Vec::with_capacity(matches.len());
	for rank in 0..2u8 {
		let mut per_query: Vec<Vec<SymbolMatch>> =
			(0..queries.len()).map(|_| Vec::new()).collect();
		for m in matches.iter().filter(|m| m.rank == rank) {
			per_query[m.query_idx].push(*m);
		}
		let longest = per_query.iter().map(Vec::len).max().unwrap_or(0);
		for pos in 0..longest {
			for group in &per_query {
				if let Some(m) = group.get(pos) {
					ranked.push(*m);
				}
			}
		}
	}

	let total_hits = ranked.len();
	let mut blocks: Vec<String> = Vec::with_capacity(MAX_SYMBOL_MATCH_BLOCKS.min(total_hits));
	for m in ranked.into_iter().take(MAX_SYMBOL_MATCH_BLOCKS) {
		// Re-read only the selected files: the fixture scan above stays bounded per file.
		let Ok(bytes) = fs::read(&files[m.file_idx]) else {
			continue;
		};
		if has_nul_byte(&bytes) {
			continue;
		}
		let Ok(raw) = String::from_utf8(bytes) else {
			continue;
		};
		let split = split_file_lines(&raw);
		let (_, items) = collect_code_outline(&split.lines, 4);
		let rel = rel_to_crate(entry, &files[m.file_idx]);
		let (lo, hi) = (m.lo, m.hi);
		let span_len = hi.saturating_sub(lo) + 1;
		if span_len <= MAX_INLINE_SYMBOL_LINES {
			let snippet = (lo..=hi.min(split.lines.len()))
				.map(|n| format!("L{n}|{}", split.lines[n - 1]))
				.collect::<Vec<_>>()
				.join("\n");
			blocks.push(format!("{rel} (L{lo}..L{hi}):\n{snippet}"));
		} else {
			let mut sub_lines = Vec::new();
			for it in &items {
				if it.start_line >= lo && it.end_line <= hi {
					let indent = "  ".repeat(it.depth);
					if it.end_line > it.start_line {
						sub_lines.push(format!(
							"L{}..L{}|{}{}",
							it.start_line, it.end_line, indent, it.signature
						));
					} else {
						sub_lines
							.push(format!("L{}|{}{}", it.start_line, indent, it.signature));
					}
				}
			}
			if sub_lines.is_empty() {
				let head = (lo..=(lo + 20).min(split.lines.len()))
					.map(|n| format!("L{n}|{}", split.lines[n - 1]))
					.collect::<Vec<_>>()
					.join("\n");
				blocks.push(format!(
					"{rel} (L{lo}..L{hi}, {span_len}L — truncated):\n{head}"
				));
			} else {
				blocks.push(format!(
					"{rel} (L{lo}..L{hi}, {span_len}L — outline; pass file='{rel}' + start_line/end_line for body):\n{}",
					sub_lines.join("\n")
				));
			}
		}
	}

	if blocks.is_empty() {
		return Err(ToolExecutionError::other(format!(
			"symbol '{}' not found in {} v{} (try `pattern` regex search or omit `symbol` to view lib.rs outline)",
			raw_queries, entry.name, entry.version
		)));
	}

	let omitted = total_hits.saturating_sub(blocks.len());
	let tail_note = if omitted > 0 {
		format!(" [+{omitted} more matches omitted; narrow `symbol` or set `file`]")
	} else {
		String::new()
	};

	Ok(format!(
		"crate: {} v{} ({total_hits} symbol match(es)){tail_note}\n{}",
		entry.name,
		entry.version,
		blocks.join("\n\n")
	))
}

fn grep_crate_sources(
	entry: &CrateEntry,
	pattern: &str,
	scope: Option<&str>,
) -> Result<String, ToolExecutionError> {
	let regex = RegexBuilder::new(pattern)
		.build()
		.map_err(|e| ToolExecutionError::other(format!("invalid regex '{pattern}': {e}")))?;

	let files = collect_crate_rs_files(entry, scope)?;
	let mut sections = Vec::new();
	let mut total_matches = 0usize;
	let mut truncated = false;

	for path in &files {
		if truncated {
			break;
		}
		let Ok(bytes) = fs::read(path) else {
			continue;
		};
		if has_nul_byte(&bytes) {
			continue;
		}
		let Ok(raw) = String::from_utf8(bytes) else {
			continue;
		};
		let split = split_file_lines(&raw);
		let mut file_hits = Vec::new();
		for (idx, &line) in split.lines.iter().enumerate() {
			if regex.is_match(line) {
				if total_matches >= MAX_CRATE_GREP_MATCHES {
					truncated = true;
					break;
				}
				total_matches += 1;
				let snippet: String = line.chars().take(180).collect();
				file_hits.push(format!("  L{}|{snippet}", idx + 1));
			}
		}
		if !file_hits.is_empty() {
			sections.push(format!(
				"{}:\n{}",
				rel_to_crate(entry, path),
				file_hits.join("\n")
			));
		}
	}

	let trunc_note = if truncated {
		format!(" [truncated at {MAX_CRATE_GREP_MATCHES}]")
	} else {
		String::new()
	};
	if sections.is_empty() {
		Ok(format!(
			"crate: {} v{} — 0 matches for '{pattern}'",
			entry.name, entry.version
		))
	} else {
		Ok(format!(
			"crate: {} v{} — {total_matches} match(es){trunc_note}\n{}",
			entry.name,
			entry.version,
			sections.join("\n")
		))
	}
}

fn read_or_list_crate_path(
	entry: &CrateEntry,
	rel_file: &str,
	start_line: Option<usize>,
	end_line: Option<usize>,
) -> Result<String, ToolExecutionError> {
	let resolved = resolve_crate_subpath(entry, rel_file)?;
	let rel = rel_to_crate(entry, &resolved);

	if resolved.is_dir() {
		let mut items = Vec::new();
		let rd =
			fs::read_dir(&resolved).map_err(|e| ToolExecutionError::other(e.to_string()))?;
		let mut entries: Vec<_> = rd.filter_map(Result::ok).collect();
		entries.sort_by_key(|e| e.file_name());
		for ent in entries {
			let name = ent.file_name().to_string_lossy().into_owned();
			if ent.path().is_dir() {
				items.push(format!("  {name}/"));
			} else {
				items.push(format!("  {name}"));
			}
		}
		return Ok(format!(
			"crate: {} v{} dir {rel}/ ({} entries)\n{}",
			entry.name,
			entry.version,
			items.len(),
			items.join("\n")
		));
	}

	let raw =
		fs::read_to_string(&resolved).map_err(|e| ToolExecutionError::other(e.to_string()))?;
	let split = split_file_lines(&raw);
	let total = split.lines.len();
	if total == 0 {
		return Ok(format!(
			"crate: {} v{} {rel} (0L, empty)",
			entry.name, entry.version
		));
	}

	let start = start_line.unwrap_or(1).max(1);
	if start > total {
		return Err(ToolExecutionError::other(format!(
			"`start_line` ({start}) exceeds {total} lines in '{rel}'"
		)));
	}
	let mut truncated = false;
	let end = match end_line {
		Some(e) => e.max(start).min(total),
		None => {
			let cap = start.saturating_add(DEFAULT_CRATE_READ_LINES - 1);
			if total > cap {
				truncated = true;
			}
			cap.min(total)
		}
	};

	let body = (start..=end)
		.map(|n| format!("L{n}|{}", split.lines[n - 1]))
		.collect::<Vec<_>>()
		.join("\n");
	let trunc_note = if truncated {
		" [truncated; pass start_line/end_line]"
	} else {
		""
	};

	Ok(format!(
		"crate: {} v{} {rel} (L{start}..L{end} of {total}){trunc_note}\n{body}",
		entry.name, entry.version
	))
}

fn outline_crate_entry(entry: &CrateEntry) -> Result<String, ToolExecutionError> {
	let mut out = format!("crate: {} v{}", entry.name, entry.version);
	if let Some(ln) = entry.lib_name.as_deref()
		&& norm_crate_key(ln) != norm_crate_key(&entry.name)
	{
		out.push_str(&format!(" [lib: {ln}]"));
	}

	let src_dir = entry.root_dir.join("src");
	if let Ok(rd) = fs::read_dir(&src_dir) {
		let mut children: Vec<String> = rd
			.filter_map(Result::ok)
			.map(|e| {
				let n = e.file_name().to_string_lossy().into_owned();
				if e.path().is_dir() {
					format!("{n}/")
				} else {
					n
				}
			})
			.collect();
		children.sort();
		if !children.is_empty() {
			out.push_str(&format!("\nsrc/: {}", children.join(", ")));
		}
	}

	if let Ok(raw) = fs::read_to_string(&entry.entry_src) {
		let split = split_file_lines(&raw);
		let (_, items) = collect_code_outline(&split.lines, 2);
		let rel = rel_to_crate(entry, &entry.entry_src);
		out.push_str(&format!(
			"\n{rel} ({}L, {} items):",
			split.lines.len(),
			items.len()
		));
		for it in items.iter().take(80) {
			let indent = "  ".repeat(it.depth);
			let _ = extract_primary_name(&it.signature);
			if it.end_line > it.start_line {
				out.push_str(&format!(
					"\n  L{}..L{}|{}{}",
					it.start_line, it.end_line, indent, it.signature
				));
			} else {
				out.push_str(&format!(
					"\n  L{}|{}{}",
					it.start_line, indent, it.signature
				));
			}
		}
		if items.len() > 80 {
			out.push_str(&format!(
				"\n  ... (+{} more items; pass `symbol` or `file`)",
				items.len() - 80
			));
		}
	}

	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::paths::CanonicalizeExt;
	use std::sync::atomic::{AtomicUsize, Ordering};

	static RANK_FIXTURE_SEQ: AtomicUsize = AtomicUsize::new(1);

	/// Synthetic crate source: 14 loose hits per query sort before the exact
	/// declarations by filename, which is the ordering that used to hide them.
	fn rank_fixture_entry() -> (CrateEntry, std::path::PathBuf) {
		let root = std::env::temp_dir().join(format!(
			"inspect-crate-rank-{}-{}",
			std::process::id(),
			RANK_FIXTURE_SEQ.fetch_add(1, Ordering::Relaxed)
		));
		let _ = fs::remove_dir_all(&root);
		fs::create_dir_all(root.join("src")).unwrap();

		let loose_a: String = (0..14)
			.map(|i| format!("pub struct CompletionCallVariant{i} {{}}\n"))
			.collect();
		let loose_b: String = (0..14)
			.map(|i| format!("pub struct SecondVariant{i} {{}}\n"))
			.collect();
		fs::write(root.join("src/a_loose.rs"), loose_a).unwrap();
		fs::write(root.join("src/b_loose.rs"), loose_b).unwrap();
		fs::write(
			root.join("src/z_exact.rs"),
			"pub struct CompletionCall {}\npub struct Second {}\n",
		)
		.unwrap();
		fs::write(root.join("src/lib.rs"), "").unwrap();

		let canon = root.canonicalize_plain().unwrap();
		let entry = CrateEntry {
			name: "rank-fixture".to_string(),
			lib_name: None,
			version: "0.0.0".to_string(),
			root_dir: canon.clone(),
			entry_src: canon.join("src/lib.rs"),
			is_workspace_member: false,
		};
		(entry, root)
	}

	#[test]
	fn exact_symbol_declaration_outranks_earlier_substring_hits() {
		let (entry, root) = rank_fixture_entry();
		let out = search_crate_symbols(&entry, "CompletionCall", None).unwrap();

		assert!(out.contains("(15 symbol match(es))"), "{out}");
		let exact = out.find("pub struct CompletionCall {}").unwrap();
		let loose = out.find("pub struct CompletionCallVariant0 {}").unwrap();
		assert!(exact < loose, "exact match must precede loose hits: {out}");
		assert!(out.contains("[+3 more matches omitted"), "{out}");

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn multi_query_symbol_search_is_ranked_and_fair() {
		let (entry, root) = rank_fixture_entry();
		let out = search_crate_symbols(&entry, "CompletionCall, Second", None).unwrap();

		let call = out.find("pub struct CompletionCall {}").unwrap();
		let second = out.find("pub struct Second {}").unwrap();
		let loose_call = out.find("pub struct CompletionCallVariant0 {}").unwrap();
		let loose_second = out.find("pub struct SecondVariant0 {}").unwrap();
		assert!(call < loose_call && second < loose_call, "{out}");
		// Round-robin within the loose tier: the second query still gets slots
		// even though the first query alone could fill the 12-block budget.
		assert!(loose_call < loose_second, "{out}");
		assert!(
			!out.contains("pub struct CompletionCallVariant5 {}"),
			"{out}"
		);
		assert!(out.contains("pub struct SecondVariant4 {}"), "{out}");
		assert!(!out.contains("pub struct SecondVariant5 {}"), "{out}");

		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn lists_dependencies_follows_reexports_and_enforces_sandbox() {
		let list = inspect_crate_sync(InspectCrateArgs::default()).unwrap();
		assert!(list.contains("cargo crates"));

		let usage = inspect_crate_sync(InspectCrateArgs {
			crate_name: Some("rig".to_string()),
			symbol: Some("Usage, CompletionCall".to_string()),
			..Default::default()
		})
		.unwrap();
		assert!(usage.contains("pub struct Usage"));
		assert!(usage.contains("pub struct CompletionCall"));

		let escape = inspect_crate_sync(InspectCrateArgs {
			crate_name: Some("rig".to_string()),
			file: Some("../../etc/passwd".to_string()),
			..Default::default()
		});
		assert!(escape.is_err());
	}
}
