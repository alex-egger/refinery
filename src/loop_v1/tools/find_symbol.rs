//! Fast workspace symbol discovery and definition indexing (`find_symbol`).

use std::{
	fs,
	path::{Path, PathBuf},
};

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	outline::{collect_code_outline, extract_primary_name},
	workspace::{
		IGNORED_DIRS, MAX_TOOL_FILE_BYTES, line_hash, read_bounded_utf8, split_file_lines,
		workspace_root,
	},
};

#[derive(Debug, Clone)]
pub struct SymbolMatch {
	pub rel_file: String,
	pub line: usize,
	pub hash: String,
	pub kind: String,
	pub name: String,
	pub signature: String,
}

/// Internal ranking wrapper; keeps the public `SymbolMatch` shape unchanged.
struct RankedMatch {
	tier: u8,
	symbol: SymbolMatch,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FindSymbolArgs {
	/// Symbol name or substring to search for (e.g. 'TurnUiState', 'build_agent', 'Verbosity')
	pub query: String,
	/// Optional symbol kind filter: 'struct', 'enum', 'fn', 'trait', 'type', 'const', 'impl', 'mod'
	#[serde(default)]
	pub kind: Option<String>,
	/// Whether to require an exact name match instead of substring (default: false)
	#[serde(default)]
	pub exact: Option<bool>,
	/// Maximum matches to return (default: 25, max: 100)
	#[serde(default)]
	pub limit: Option<usize>,
}

pub struct FindSymbol;

impl rig::tool::Tool for FindSymbol {
	const NAME: &'static str = "find_symbol";
	type Error = ToolExecutionError;
	type Args = FindSymbolArgs;
	type Output = String;

	fn description(&self) -> String {
		"Fast Rust symbol lookup and jump-to-definition with live 'file:LINE#HASH' anchors."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"required": ["query"],
			"properties": {
				"query": {
					"type": "string",
					"description": "Symbol name or substring"
				},
				"kind": {
					"type": "string",
					"enum": ["struct", "enum", "fn", "method", "trait", "type", "const", "impl", "mod"],
					"description": "Filter by kind"
				},
				"exact": {
					"type": "boolean",
					"description": "Require exact match (default: false)"
				},
				"limit": {
					"type": "integer",
					"description": "Max matches (default: 25, max: 100)"
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		find_symbol_exec(args)
	}
}

pub(super) fn find_symbol_exec(args: FindSymbolArgs) -> Result<String, ToolExecutionError> {
	let q = args.query.trim();
	if q.is_empty() {
		return Err(ToolExecutionError::other("`query` must not be empty"));
	}

	let exact = args.exact.unwrap_or(false);
	let kind_filter = args.kind.as_deref().map(|k| k.to_lowercase());
	let limit = args.limit.unwrap_or(25).clamp(1, 100);

	// Lowercase each needle once (needed only for the non-ASCII fallback), never per file.
	let q_lower = q.to_lowercase();
	let q_leaf = q
		.rsplit("::")
		.next()
		.filter(|leaf| !leaf.is_empty())
		.unwrap_or(q);
	let q_leaf_lower = q_leaf.to_lowercase();

	let active_root = workspace_root();
	let root = active_root.as_path();
	let mut rs_files = Vec::new();
	collect_rust_files(root, root, &mut rs_files);

	let mut matches: Vec<RankedMatch> = Vec::new();

	for (rel_path, abs_path) in rs_files {
		let Ok(content) = read_bounded_utf8(&abs_path, MAX_TOOL_FILE_BYTES) else {
			continue;
		};
		// Fast pre-filter: skip parsing unless the query (or its `::leaf`) appears in the file.
		let fast_hit = contains_case_insensitive(&content, q, &q_lower)
			|| (q_leaf != q && contains_case_insensitive(&content, q_leaf, &q_leaf_lower));
		if !fast_hit {
			continue;
		}

		let split = split_file_lines(&content);
		let (_imports, items) = collect_code_outline(&split.lines, 4);

		for item in items {
			let sig = item.signature.trim();
			let kind = detect_item_kind(sig);

			if let Some(ref k) = kind_filter
				&& &kind != k
			{
				continue;
			}

			let primary_name = extract_primary_name(sig).unwrap_or_else(|| sig.to_string());
			let Some(tier) =
				relevance_tier(&primary_name, sig, q, &q_lower, q_leaf, &q_leaf_lower)
			else {
				continue;
			};
			// `exact: true` keeps the historic contract: name hits only, not signature hits.
			if exact && tier > 1 {
				continue;
			}

			let start_line = item.start_line;
			let hash = split
				.lines
				.get(start_line - 1)
				.map(|l| line_hash(l).to_string())
				.unwrap_or_else(|| "00".to_string());

			matches.push(RankedMatch {
				tier,
				symbol: SymbolMatch {
					rel_file: rel_path.clone(),
					line: start_line,
					hash,
					kind,
					name: primary_name,
					signature: sig.to_string(),
				},
			});
		}
	}

	if matches.is_empty() {
		let kind_note = kind_filter
			.as_deref()
			.map(|k| format!(" of kind '{k}'"))
			.unwrap_or_default();
		return Ok(format!(
			"find_symbol: 0 symbols found matching '{q}'{kind_note}"
		));
	}

	let total_found = matches.len();
	// Rank across the whole workspace before applying `limit`, so an exact hit in a
	// later file cannot be crowded out by an earlier alphabetical substring hit.
	let matches = rank_matches(matches, limit);
	let shown = matches.len();
	let header = if total_found > shown {
		format!("find_symbol: {total_found} match(es) for '{q}' (showing top {shown}):")
	} else {
		format!("find_symbol: {total_found} match(es) for '{q}':")
	};

	let mut out = vec![header];
	for ranked in matches {
		let sym = ranked.symbol;
		out.push(format!(
			"• {} {} — {}:{}#{}\n  {}",
			sym.kind, sym.name, sym.rel_file, sym.line, sym.hash, sym.signature
		));
	}

	Ok(out.join("\n"))
}

/// Safety cap on collected candidates, applied only after relevance ranking.
const MAX_CANDIDATES: usize = 1000;

fn rank_matches(mut matches: Vec<RankedMatch>, limit: usize) -> Vec<RankedMatch> {
	matches.sort_by(|a, b| {
		(a.tier, &a.symbol.rel_file, a.symbol.line).cmp(&(
			b.tier,
			&b.symbol.rel_file,
			b.symbol.line,
		))
	});
	matches.truncate(MAX_CANDIDATES.min(limit));
	matches
}

/// Zero-allocation case-insensitive substring search for ASCII needles; Unicode
/// needles fall back to a single lowercased comparison using `needle_lower`.
fn contains_case_insensitive(haystack: &str, needle: &str, needle_lower: &str) -> bool {
	if needle.is_empty() {
		return true;
	}
	if needle.is_ascii() {
		let nb = needle.as_bytes();
		haystack
			.as_bytes()
			.windows(nb.len())
			.any(|w| w.eq_ignore_ascii_case(nb))
	} else {
		haystack.to_lowercase().contains(needle_lower)
	}
}

/// Case-insensitive prefix check, allocation-free for ASCII needles.
fn starts_with_case_insensitive(haystack: &str, needle: &str, needle_lower: &str) -> bool {
	if needle.is_empty() {
		return true;
	}
	if needle.is_ascii() {
		let nb = needle.as_bytes();
		let hb = haystack.as_bytes();
		hb.len() >= nb.len() && hb[..nb.len()].eq_ignore_ascii_case(nb)
	} else {
		haystack.to_lowercase().starts_with(needle_lower)
	}
}

fn eq_case_insensitive(value: &str, needle: &str, needle_lower: &str) -> bool {
	if value.is_ascii() && needle.is_ascii() {
		value.eq_ignore_ascii_case(needle)
	} else {
		value.to_lowercase() == needle_lower
	}
}

/// Relevance tier: 0 exact name, 1 case-insensitive exact name, 2 name prefix,
/// 3 name substring, 4 signature-only. `None` means no match at all.
fn relevance_tier(
	primary_name: &str,
	sig: &str,
	q: &str,
	q_lower: &str,
	q_leaf: &str,
	q_leaf_lower: &str,
) -> Option<u8> {
	let leaf = primary_name.rsplit("::").next().unwrap_or(primary_name);
	let names = [primary_name, leaf];
	let needles = [(q, q_lower), (q_leaf, q_leaf_lower)];

	for name in names {
		for (n, _) in needles {
			if name == n {
				return Some(0);
			}
		}
	}
	for name in names {
		for (n, nl) in needles {
			if eq_case_insensitive(name, n, nl) {
				return Some(1);
			}
		}
	}
	for name in names {
		for (n, nl) in needles {
			if starts_with_case_insensitive(name, n, nl) {
				return Some(2);
			}
		}
	}
	for name in names {
		for (n, nl) in needles {
			if contains_case_insensitive(name, n, nl) {
				return Some(3);
			}
		}
	}
	for (n, nl) in needles {
		if contains_case_insensitive(sig, n, nl) {
			return Some(4);
		}
	}
	None
}

fn detect_item_kind(sig: &str) -> String {
	let s = sig.trim_start();
	if s.starts_with("struct ") || s.contains(" struct ") {
		"struct".to_string()
	} else if s.starts_with("enum ") || s.contains(" enum ") {
		"enum".to_string()
	} else if s.starts_with("fn ") || s.contains(" fn ") {
		"fn".to_string()
	} else if s.starts_with("trait ") || s.contains(" trait ") {
		"trait".to_string()
	} else if s.starts_with("type ") || s.contains(" type ") {
		"type".to_string()
	} else if s.starts_with("const ") || s.contains(" const ") {
		"const".to_string()
	} else if s.starts_with("impl ") || s.contains(" impl ") {
		"impl".to_string()
	} else if s.starts_with("mod ") || s.contains(" mod ") {
		"mod".to_string()
	} else {
		"item".to_string()
	}
}

fn collect_rust_files(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf)>) {
	let Ok(rd) = fs::read_dir(dir) else {
		return;
	};

	for entry in rd.flatten() {
		let Ok(ft) = entry.file_type() else {
			continue;
		};
		if ft.is_symlink() {
			continue;
		}
		let path = entry.path();
		let fname = entry.file_name();
		let fname_str = fname.to_string_lossy();

		if ft.is_dir() {
			if !IGNORED_DIRS.contains(&fname_str.as_ref()) {
				collect_rust_files(&path, root, out);
			}
		} else if ft.is_file()
			&& fname_str.ends_with(".rs")
			&& let Ok(rel) = path.strip_prefix(root)
		{
			out.push((rel.to_string_lossy().replace('\\', "/"), path));
		}
	}
}
#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn find_symbol_locates_existing_types_with_anchors() {
		let res = find_symbol_exec(FindSymbolArgs {
			query: "FindSymbol".to_string(),
			exact: Some(true),
			..Default::default()
		})
		.unwrap();

		assert!(res.contains("FindSymbol"));
		assert!(res.contains("src/loop_v1/tools/find_symbol.rs:"));
		assert!(res.contains("#"));
	}

	#[test]
	fn detect_item_kind_classifies_rust_declarations() {
		assert_eq!(detect_item_kind("pub struct Foo"), "struct");
		assert_eq!(detect_item_kind("pub enum Bar"), "enum");
		assert_eq!(detect_item_kind("pub async fn baz()"), "fn");
		assert_eq!(detect_item_kind("pub trait Quux"), "trait");
		assert_eq!(detect_item_kind("impl Foo"), "impl");
	}
	#[test]
	fn contains_case_insensitive_covers_ascii_unicode_and_boundaries() {
		let lower = "config";
		assert!(contains_case_insensitive(
			"struct Config {",
			"CONFIG",
			lower
		));
		assert!(contains_case_insensitive("Config", "con", "con"));
		assert!(!contains_case_insensitive("Cfg", "CONFIG", lower));
		assert!(contains_case_insensitive("whatever", "", ""));
		assert!(!contains_case_insensitive("a", "abc", "abc"));
		assert!(contains_case_insensitive("café Config", "CONFIG", lower));

		let unicode = "Über";
		let unicode_lower = unicode.to_lowercase();
		assert!(contains_case_insensitive(
			"wert Über alles",
			unicode,
			&unicode_lower
		));
		assert!(!contains_case_insensitive(
			"wert uber alles",
			unicode,
			&unicode_lower
		));
	}

	#[test]
	fn relevance_tier_ranks_exact_names_above_other_matches() {
		let q = "Config";
		let lower = "config";
		assert_eq!(
			relevance_tier("Config", "struct Config", q, lower, q, lower),
			Some(0)
		);
		assert_eq!(
			relevance_tier("config", "struct config", q, lower, q, lower),
			Some(1)
		);
		assert_eq!(
			relevance_tier("ConfigHelper", "struct ConfigHelper", q, lower, q, lower),
			Some(2)
		);
		assert_eq!(
			relevance_tier(
				"MyConfigHelper",
				"struct MyConfigHelper",
				q,
				lower,
				q,
				lower
			),
			Some(3)
		);
		assert_eq!(
			relevance_tier("Foo", "struct Foo where T: Config", q, lower, q, lower),
			Some(4)
		);
		assert_eq!(
			relevance_tier("Foo", "struct Foo", q, lower, q, lower),
			None
		);
		// A `::leaf` query is ranked just like the bare leaf name.
		assert_eq!(
			relevance_tier(
				"Config",
				"struct Config",
				"tool::Config",
				"tool::config",
				q,
				lower
			),
			Some(0)
		);
	}

	fn candidate(tier: u8, rel_file: &str, line: usize) -> RankedMatch {
		RankedMatch {
			tier,
			symbol: SymbolMatch {
				rel_file: rel_file.to_string(),
				line,
				hash: "ab".to_string(),
				kind: "struct".to_string(),
				name: "Sample".to_string(),
				signature: "pub struct Sample".to_string(),
			},
		}
	}

	#[test]
	fn rank_matches_prefers_exact_match_in_later_alphabetical_file() {
		let ranked = rank_matches(
			vec![
				candidate(3, "src/a.rs", 5), // substring hit in an earlier file
				candidate(4, "src/b.rs", 1),
				candidate(0, "src/z.rs", 42), // exact hit in a later file
			],
			1,
		);
		assert_eq!(ranked.len(), 1);
		assert_eq!(ranked[0].tier, 0);
		assert_eq!(ranked[0].symbol.rel_file, "src/z.rs");
	}

	#[test]
	fn rank_matches_uses_file_and_line_as_stable_tie_breakers() {
		let ranked = rank_matches(
			vec![
				candidate(1, "src/b.rs", 2),
				candidate(1, "src/a.rs", 9),
				candidate(1, "src/a.rs", 3),
				candidate(0, "src/z.rs", 1),
			],
			4,
		);
		let order: Vec<_> = ranked
			.iter()
			.map(|r| (r.symbol.rel_file.as_str(), r.symbol.line))
			.collect();
		assert_eq!(
			order,
			vec![
				("src/z.rs", 1),
				("src/a.rs", 3),
				("src/a.rs", 9),
				("src/b.rs", 2),
			]
		);
	}
}
