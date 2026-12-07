//! Structural file outline tool (`file_outline`) and workspace symbol resolver.
//!
//! Submodules:
//! - [`lexer`]: Comment- and string-skipping Rust code range & identifier boundary scanner.
//! - [`parser`]: Brace-aware declaration, import-block, and Markdown heading parser.
//! - [`symbols`]: Scoped/multi-symbol span resolution and workspace reference locator.

mod lexer;
mod parser;
mod symbols;

pub(crate) use lexer::{find_ident_offsets, is_ident_byte, rust_code_byte_ranges};
pub(crate) use parser::{collect_code_outline, extract_primary_name, is_markdown_path};
#[cfg(test)]
pub(crate) use symbols::find_symbol_spans;
pub(crate) use symbols::{
	find_multi_symbol_spans, match_code_symbol_spans, summarize_remaining_symbols,
};

use parser::{extract_code_outline, extract_markdown_outline};
use refinery_base::paths::CanonicalizeExt;
use symbols::locate_workspace_symbol;

use core::result::Result;
use std::{
	collections::HashSet,
	fs,
	path::{Path, PathBuf},
};

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use super::workspace::{
	IGNORED_DIRS, MAX_TOOL_FILE_BYTES, display_relative, is_secret_path, read_bounded_utf8,
	resolve_workspace_path, split_file_lines, workspace_root,
};
const DEFAULT_OUTLINE_MAX_DEPTH: usize = 2;
const MAX_OUTLINE_DEPTH_CAP: usize = 4;
/// Maximum files outlined in one multi-target call; excess files trigger an explicit hint.
const MAX_MULTI_OUTLINE_FILES: usize = 12;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FileOutlineArgs {
	#[serde(default, alias = "path")]
	pub file: Option<String>,
	#[serde(default)]
	pub files: Option<Vec<String>>,
	#[serde(default)]
	pub max_depth: Option<usize>,
	#[serde(default)]
	pub symbol: Option<String>,
}

/// Structural outline & workspace symbol/reference map tool.
pub struct FileOutline;

impl rig::tool::Tool for FileOutline {
	const NAME: &'static str = "file_outline";
	type Error = ToolExecutionError;
	type Args = FileOutlineArgs;
	type Output = String;

	fn description(&self) -> String {
		"Structural code/Markdown outline and symbol locator with 'START#HASH..END#HASH' anchors.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"file": {
					"type": "string",
					"description": "File or directory path"
				},
				"files": {
					"type": "array",
					"items": { "type": "string" },
					"description": "List of paths to outline in one call (max 12; deduped in first-seen order; excess files trigger a truncation hint)"
				},
				"max_depth": {
					"type": "integer",
					"minimum": 1,
					"maximum": 4,
					"description": "Nesting depth 1..=4 (default: 2 single, 1 multi)"
				},
				"symbol": {
					"type": "string",
					"description": "Optional symbol to locate definitions and references"
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		file_outline_exec(args)
	}
}

#[cfg(test)]
pub(super) fn file_outline(
	file: String,
	max_depth: Option<usize>,
) -> Result<String, ToolExecutionError> {
	file_outline_exec(FileOutlineArgs {
		file: Some(file),
		max_depth,
		..Default::default()
	})
}

fn file_outline_exec(args: FileOutlineArgs) -> Result<String, ToolExecutionError> {
	let sym_opt = args
		.symbol
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty());

	let mut raw_targets: Vec<String> = Vec::new();
	if let Some(f) = args
		.file
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
	{
		raw_targets.push(f.to_string());
	}
	if let Some(list) = args.files {
		for item in list {
			let t = item.trim();
			if !t.is_empty() && !raw_targets.iter().any(|x| x == t) {
				raw_targets.push(t.to_string());
			}
		}
	}

	if raw_targets.is_empty() {
		if sym_opt.is_some() {
			raw_targets.push(".".to_string());
		} else {
			return Err(ToolExecutionError::other(
				"provide `file`, `files`, or `symbol`",
			));
		}
	}

	if let Some(sym) = sym_opt {
		return locate_workspace_symbol(&raw_targets, sym);
	}

	if raw_targets.len() == 1 {
		let resolved = resolve_workspace_path(&raw_targets[0])?;
		if resolved.is_file() {
			let depth = args
				.max_depth
				.unwrap_or(DEFAULT_OUTLINE_MAX_DEPTH)
				.clamp(1, MAX_OUTLINE_DEPTH_CAP);
			return outline_single_path(&resolved, depth);
		}
	}

	let depth = args.max_depth.unwrap_or(1).clamp(1, MAX_OUTLINE_DEPTH_CAP);
	let mut files = Vec::new();
	let mut visited = HashSet::new();
	let mut truncated = false;
	for raw in &raw_targets {
		let p = resolve_workspace_path(raw)?;
		collect_outline_files(
			&p,
			&mut visited,
			&mut files,
			&mut truncated,
			MAX_MULTI_OUTLINE_FILES,
		)?;
	}

	if files.is_empty() {
		return Ok("(no outlineable files found)".to_string());
	}

	let mut sections = Vec::with_capacity(files.len() + 1);
	let trunc_note = if truncated {
		format!(" [truncated at {MAX_MULTI_OUTLINE_FILES} files]")
	} else {
		String::new()
	};
	sections.push(format!(
		"code_map: {} file(s) (max_depth: {depth}){trunc_note}",
		files.len()
	));
	for f in &files {
		if let Ok(sec) = outline_single_path(f, depth) {
			sections.push(sec);
		}
	}
	Ok(sections.join("\n\n"))
}

// Inlined on purpose, like `extract_code_outline`: the two fold into one function.
#[inline]
fn outline_single_path(
	resolved: &Path,
	depth_limit: usize,
) -> Result<String, ToolExecutionError> {
	let raw = read_bounded_utf8(resolved, MAX_TOOL_FILE_BYTES)?;
	let split = split_file_lines(&raw);
	let total_lines = split.lines.len();
	let is_md = is_markdown_path(resolved);
	let entries = if is_md {
		extract_markdown_outline(&split.lines, depth_limit)
	} else {
		extract_code_outline(&split.lines, depth_limit)
	};

	let rel = display_relative(resolved);
	let header = format!("file: {rel} ({total_lines}L, {} items)", entries.len());
	if entries.is_empty() {
		Ok(format!("{header}\n(no outline declarations found)"))
	} else {
		Ok(format!("{header}\n{}", entries.join("\n")))
	}
}

fn collect_outline_files(
	path: &Path,
	visited: &mut HashSet<PathBuf>,
	out: &mut Vec<PathBuf>,
	truncated: &mut bool,
	cap: usize,
) -> Result<(), ToolExecutionError> {
	if out.len() >= cap {
		*truncated = true;
		return Ok(());
	}
	if path.is_file() {
		out.push(path.to_path_buf());
		return Ok(());
	}
	if !path.is_dir() {
		return Ok(());
	}
	if let Ok(canon) = path.canonicalize_plain()
		&& (!canon.starts_with(workspace_root()) || !visited.insert(canon))
	{
		return Ok(());
	}
	let mut entries: Vec<_> = fs::read_dir(path)
		.map_err(|e| ToolExecutionError::other(e.to_string()))?
		.filter_map(Result::ok)
		.collect();
	entries.sort_by_key(|e| e.file_name());

	for ent in entries {
		if out.len() >= cap {
			*truncated = true;
			return Ok(());
		}
		let Ok(ft) = ent.file_type() else {
			continue;
		};
		if ft.is_symlink() {
			continue;
		}
		let name = ent.file_name();
		let name_str = name.to_string_lossy();
		let ep = ent.path();
		if ft.is_dir() {
			if IGNORED_DIRS.contains(&name_str.as_ref()) {
				continue;
			}
			collect_outline_files(&ep, visited, out, truncated, cap)?;
		} else if ft.is_file() && !is_secret_path(&ep) {
			let ext = ep.extension().and_then(|s| s.to_str()).unwrap_or("");
			if matches!(ext, "rs" | "md" | "py" | "ts" | "tsx" | "js") {
				out.push(ep);
			}
		}
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn code_outline_tracks_imports_attrs_and_ignores_braces_in_strings() {
		let src = [
			"use std::fs;",
			"use std::{",
			"    io, path::Path,",
			"};",
			"",
			"/// Documentation for Config",
			"#[derive(Debug, Clone)]",
			"pub struct Config<'a> {",
			"    pub label: &'a str,",
			"}",
			"",
			"impl<'a> Config<'a> {",
			"    pub fn brace_tricky(&self) -> &'static str {",
			"        let _ch = '{';",
			"        let _raw = r#\" } not a closing brace { \"#;",
			"        \"also } ignored\"",
			"    }",
			"}",
		];
		let outline = extract_code_outline(&src, 2);
		assert_eq!(outline.len(), 4);
		assert!(outline[0].starts_with("1#") && outline[0].contains("..4#"));
		assert!(outline[0].contains("use ... (2 imports)"));

		assert!(outline[1].starts_with("8#") && outline[1].contains("..10#"));
		assert!(outline[1].contains("[#[attr] 7#"));

		let struct_spans = find_symbol_spans(&src, false, "Config").unwrap();
		assert_eq!(struct_spans[0], (6, 10));

		let method_spans = find_symbol_spans(&src, false, "Config::brace_tricky").unwrap();
		assert_eq!(method_spans, vec![(13, 17)]);
	}

	#[test]
	fn markdown_outline_skips_fences_and_resolves_section_spans() {
		let md = [
			"# Heading One",
			"intro text",
			"```bash",
			"# not a heading",
			"```",
			"## Sub Section",
			"details",
			"# Heading Two",
			"end",
		];
		let outline = extract_markdown_outline(&md, 2);
		assert_eq!(outline.len(), 3);

		let sub_span = find_symbol_spans(&md, true, "Sub Section").unwrap();
		assert_eq!(sub_span, vec![(6, 7)]);
	}

	#[test]
	fn multi_outline_batch_is_capped_at_twelve_with_truncation_hint() {
		let dir = crate::workspace::WORKSPACE_ROOT.join("target/test_outline_cap");
		let _ = fs::remove_dir_all(&dir);
		fs::create_dir_all(&dir).unwrap();
		for n in 0..15 {
			fs::write(
				dir.join(format!("f{n:02}.rs")),
				format!("pub fn f{}() {{}}\n", n),
			)
			.unwrap();
		}

		let out = file_outline_exec(FileOutlineArgs {
			file: Some("target/test_outline_cap".to_string()),
			..Default::default()
		})
		.unwrap();
		assert!(out.contains("code_map: 12 file(s)"));
		assert!(out.contains("[truncated at 12 files]"));
		assert!(out.contains("f00.rs"));
		assert!(out.contains("f11.rs"));
		assert!(!out.contains("f14.rs"));
		let _ = fs::remove_dir_all(&dir);
	}
}
