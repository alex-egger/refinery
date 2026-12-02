//! Strongly-typed `patch_lines` tool (`EditOp`, `LineEdit`, atomic hunk application, and preview).

use core::result::Result;
#[cfg(test)]
use std::fs;

use rig::tool::ToolExecutionError;
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};

use super::with_verify_hint;
use crate::loop_v1::tools::workspace::{
	LineAnchor, MAX_TOOL_FILE_BYTES, active_cargo_lock, atomic_write_file, content_revision,
	display_relative, format_numbered_range, read_bounded_utf8, resolve_workspace_write_path,
	split_file_lines,
};

// Post-edit previews intentionally show only the changed lines (with fresh `LINE#HASH`
// anchors), not surrounding context, to keep model I/O compact.

/// Strongly-typed line-edit operation mode deserialized via `serde`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditOp {
	#[default]
	Replace,
	#[serde(alias = "substitute")]
	Sub,
	#[serde(alias = "before")]
	InsertBefore,
	#[serde(alias = "after")]
	InsertAfter,
	Append,
	Delete,
}

fn deserialize_opt_anchor<'de, D>(deserializer: D) -> Result<Option<LineAnchor>, D::Error>
where
	D: Deserializer<'de>,
{
	let opt = Option::<String>::deserialize(deserializer)?;
	match opt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
		None => Ok(None),
		Some(raw) => raw
			.parse::<LineAnchor>()
			.map(Some)
			.map_err(de::Error::custom),
	}
}

/// Strongly-typed atomic hunk specification for [`PatchLines`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LineEdit {
	#[serde(default)]
	pub op: EditOp,
	#[serde(default, deserialize_with = "deserialize_opt_anchor")]
	pub start: Option<LineAnchor>,
	#[serde(default, deserialize_with = "deserialize_opt_anchor")]
	pub end: Option<LineAnchor>,
	#[serde(default)]
	pub replacement: Option<String>,
	#[serde(default)]
	pub find: Option<String>,
	#[serde(default)]
	pub replace: Option<String>,
	#[serde(default)]
	pub all: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct PatchLinesArgs {
	pub file: String,
	pub edits: Vec<LineEdit>,
	/// Optional full-content revision from the read that produced the anchors (empty = omitted).
	#[serde(default)]
	pub expected_rev: Option<String>,
	#[serde(default)]
	pub verify: Option<bool>,
	#[serde(default)]
	pub rollback_on_failure: Option<bool>,
	#[serde(default)]
	pub compact: Option<bool>,
	#[serde(default)]
	pub dry_run: Option<bool>,
}

/// Surgically edit a workspace file using `LINE#HASH` anchors from `read_file`, `file_outline`, `grep`, or `cargo_check`.
pub struct PatchLines;

impl rig::tool::Tool for PatchLines {
	const NAME: &'static str = "patch_lines";
	type Error = ToolExecutionError;
	type Args = PatchLinesArgs;
	type Output = String;

	fn description(&self) -> String {
		"Surgically edit, micro-substitute (`op: 'sub'`), insert into, append to (`op: 'append'`), or delete line ranges in a workspace file using `LINE#HASH` anchors. Multiple non-overlapping edits can be batched atomically, returning compact post-edit `LINE#HASH` anchors so follow-up edits do not need `read_file`. Optional `expected_rev` guards against stale reads; every result reports old->new revisions.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"file": {
					"type": "string",
					"description": "Workspace-relative path to the file to edit"
				},
				"expected_rev": {
					"type": "string",
					"description": "Optional full-content rev from the read that produced the anchors; on mismatch the edit is rejected with a narrow-reread hint (empty = omitted)"
				},
				"verify": {
					"type": "boolean",
					"description": "Optional flag to run an inline pre-flight `cargo check` on Rust edits before concluding (default: false). Rolls back on compiler error."
				},
				"rollback_on_failure": {
					"type": "boolean",
					"description": "When `verify: true`, automatically revert the edit if `cargo check` fails (default: true)."
				},
				"compact": {
					"type": "boolean",
					"description": "Optional flag to return a minimal 1-line confirmation with no preview (default: false). The normal preview already shows only changed lines with fresh anchors"
				},
				"dry_run": {
					"type": "boolean",
					"description": "Preview affected line changes and diff without modifying the file on disk (default: false)"
				},
				"edits": {
					"type": "array",
					"description": "Non-overlapping line edits to apply atomically",
					"items": {
						"type": "object",
						"properties": {
							"op": {
								"type": "string",
								"enum": ["replace", "sub", "insert_after", "insert_before", "append", "delete"],
								"description": "Edit mode (defaults to 'replace'). Use 'sub' with `find` + `replace` for inline/substring micro-edits without re-emitting full lines; 'insert_after'/'insert_before' to insert relative to `start`; 'append' to append `replacement` at EOF without needing `start`; 'delete' to remove `start..=end`."
							},
							"start": {
								"type": "string",
								"description": "Anchor `LINE#HASH` (e.g. `42#a7`), `BOF`, or `EOF` (optional when `op` is 'append')"
							},
							"end": {
								"type": "string",
								"description": "Optional inclusive end anchor `LINE#HASH` for 'replace', 'sub', or 'delete' (defaults to `start`)"
							},
							"replacement": {
								"type": "string",
								"description": "Full replacement or inserted line(s) separated by `\\n` for 'replace', 'insert_after', 'insert_before', or 'append'"
							},
							"find": {
								"type": "string",
								"description": "Exact substring (or multi-line snippet) to match inside `start..=end` when `op` is 'sub'"
							},
							"replace": {
								"type": "string",
								"description": "Replacement substring when `op` is 'sub' (pass \"\" to delete `find`)"
							},
							"all": {
								"type": "boolean",
								"description": "When `op` is 'sub', replace every occurrence of `find` in `start..=end` (defaults to false, which requires a single unambiguous match)"
							}
						}
					}
				}
			},
			"required": ["file", "edits"]
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		patch_lines_exec(args).await
	}
}

pub(super) struct PatchOutcome {
	pub new_content: String,
	pub applied: usize,
	pub total_lines: usize,
	pub preview: String,
}

/// Identity wording for a rolled-back pre-flight edit: only the restored rev is live.
fn preflight_rollback_identity(old_rev: &str, new_rev: &str) -> String {
	format!("restored rev={old_rev}, prospective rev={new_rev} discarded")
}

/// Identity wording for a retained failed pre-flight edit (new content stays live, verify pending).
fn preflight_retained_identity(new_rev: &str) -> String {
	format!("edit retained at rev={new_rev}; verification pending")
}

async fn patch_lines_exec(args: PatchLinesArgs) -> Result<String, ToolExecutionError> {
	let resolved = resolve_workspace_write_path(&args.file)?;
	if resolved.is_dir() {
		return Err(ToolExecutionError::other(format!(
			"'{}' is a directory, not a file",
			display_relative(&resolved)
		)));
	}

	let rel_name = display_relative(&resolved);
	let should_verify = args.verify.unwrap_or(false);
	let rollback = args.rollback_on_failure.unwrap_or(true);
	let is_rust_file = rel_name.ends_with(".rs") || rel_name.ends_with("Cargo.toml");
	let is_dry_run = args.dry_run.unwrap_or(false);

	// Hold the per-target Cargo lock across read -> write -> preflight check -> rollback when
	// `verify: true` so concurrent subagents sharing a target dir cannot interleave preflight builds.
	let _cargo_guard = if !is_dry_run && should_verify && is_rust_file {
		Some(active_cargo_lock().lock_owned().await)
	} else {
		None
	};

	let raw = read_bounded_utf8(&resolved, MAX_TOOL_FILE_BYTES)?;
	let old_rev = content_revision(&raw);
	if let Some(expected) = args
		.expected_rev
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
		&& expected != old_rev
	{
		return Err(ToolExecutionError::other(format!(
			"revision mismatch in '{rel_name}': expected_rev={expected}, current rev={old_rev}; re-read the file narrowly (e.g. `read_file` with `ranges` around the intended lines) and retry with the fresh rev"
		)));
	}

	let outcome = apply_edits_to_text(&raw, &args.edits, &rel_name)?;
	let new_rev = content_revision(&outcome.new_content);
	let rev_chain = format!("{old_rev}->{new_rev}");

	let noun = if outcome.applied == 1 {
		"edit"
	} else {
		"edits"
	};

	if is_dry_run {
		let is_compact = args.compact.unwrap_or(false);
		let preview_block = if is_compact {
			String::new()
		} else {
			format!("{}\n", outcome.preview)
		};
		return Ok(format!(
			"patch_lines (dry run): would apply {} {noun} to {rel_name} (total_lines: {}, rev={rev_chain}; prospective only)\n{preview_block}(dry run: file was not modified on disk)",
			outcome.applied, outcome.total_lines
		));
	}

	atomic_write_file(&resolved, outcome.new_content.as_bytes())?;

	if should_verify && is_rust_file {
		let (ok, check_report) =
			crate::loop_v1::tools::cargo::run_preflight_check_locked().await?;
		if !ok {
			if rollback {
				let _ = atomic_write_file(&resolved, raw.as_bytes());
				let identity = preflight_rollback_identity(&old_rev, &new_rev);
				return Ok(format!(
					"patch_lines: pre-flight check failed (edit rolled back to prevent broken state; {identity}):\n{check_report}\nFix the compiler errors above and re-apply."
				));
			}
			let identity = preflight_retained_identity(&new_rev);
			return Ok(with_verify_hint(
				format!("patch_lines: pre-flight check failed ({identity}):\n{check_report}"),
				&[&rel_name],
			));
		}
		let is_compact = args.compact.unwrap_or(false);
		let preview_block = if is_compact {
			String::new()
		} else {
			format!("{}\n", outcome.preview)
		};
		return Ok(with_verify_hint(
			format!(
				"patched: {rel_name} (applied {} {noun}, total_lines: {}, rev={rev_chain})\n{preview_block}[pre-flight: cargo check passed ✓]",
				outcome.applied, outcome.total_lines
			),
			&[&rel_name],
		));
	}
	let verify_suffix = if should_verify {
		"\n[pre-flight: skipped (non-Rust file)]"
	} else {
		""
	};

	let is_compact = args.compact.unwrap_or(false);
	let preview_block = if is_compact {
		String::new()
	} else {
		format!("\n{}", outcome.preview)
	};

	Ok(with_verify_hint(
		format!(
			"patched: {rel_name} (applied {} {noun}, total_lines: {}, rev={rev_chain}){preview_block}{verify_suffix}",
			outcome.applied, outcome.total_lines
		),
		&[&rel_name],
	))
}

pub(super) fn apply_edits_to_text(
	raw: &str,
	edits: &[LineEdit],
	file_label: &str,
) -> Result<PatchOutcome, ToolExecutionError> {
	if edits.is_empty() {
		return Err(ToolExecutionError::other("`edits` must not be empty"));
	}

	let split = split_file_lines(raw);
	let was_empty = split.lines.is_empty();
	let mut lines: Vec<String> = split.lines.into_iter().map(str::to_owned).collect();

	struct ResolvedEdit {
		lo: usize,
		hi: usize,
		new_lines: Vec<String>,
	}

	let mut resolved_edits = Vec::with_capacity(edits.len());

	for edit in edits {
		let require_start = || -> Result<LineAnchor, ToolExecutionError> {
			edit.start.ok_or_else(|| {
				ToolExecutionError::other("`start` anchor is required for this edit operation")
			})
		};

		let split_replacement = |text: &str| -> Vec<String> {
			text.split('\n')
				.map(|s| s.strip_suffix('\r').unwrap_or(s).to_string())
				.collect()
		};

		let resolved = match edit.op {
			EditOp::Append => {
				if let Some(anchor) = edit.start
					&& anchor != LineAnchor::Eof
				{
					return Err(ToolExecutionError::other(
						"when `op` is 'append', omit `start` or set it to 'EOF'",
					));
				}
				if edit.end.is_some() {
					return Err(ToolExecutionError::other(
						"`end` must be omitted when `op` is 'append'",
					));
				}
				let text = edit
					.replacement
					.as_deref()
					.or(edit.replace.as_deref())
					.ok_or_else(|| {
						ToolExecutionError::other("'append' requires `replacement` text")
					})?;
				ResolvedEdit {
					lo: lines.len(),
					hi: lines.len(),
					new_lines: split_replacement(text),
				}
			}
			EditOp::Sub => {
				let s_line = require_start()?.resolve_line(&lines)?;
				let e_line = match edit.end {
					Some(e) => e.resolve_line(&lines)?,
					None => s_line,
				};
				if e_line < s_line {
					return Err(ToolExecutionError::other(format!(
						"edit `end` line ({e_line}) is before `start` line ({s_line})"
					)));
				}
				let needle_raw = edit.find.as_deref().ok_or_else(|| {
					ToolExecutionError::other("`op: 'sub'` requires `find` text")
				})?;
				let needle = needle_raw.replace("\r\n", "\n");
				if needle.is_empty() {
					return Err(ToolExecutionError::other(
						"`find` in `op: 'sub'` must not be empty",
					));
				}
				let rep_raw = edit
					.replace
					.as_deref()
					.or(edit.replacement.as_deref())
					.ok_or_else(|| {
						ToolExecutionError::other(
							"`op: 'sub'` requires `replace` text (use \"\" to delete substring)",
						)
					})?;
				let rep = rep_raw.replace("\r\n", "\n");

				let region = lines[s_line - 1..e_line].join("\n");
				let count = region.matches(&needle).count();
				if count == 0 {
					return Err(ToolExecutionError::other(format!(
						"`find` text {:?} not found in lines {s_line}..={e_line}:\n{}",
						needle,
						format_numbered_range(&lines, s_line, e_line)
					)));
				}
				if count > 1 && !edit.all {
					return Err(ToolExecutionError::other(format!(
						"`find` text {:?} matched {count} times in lines {s_line}..={e_line}; pass `all: true` to replace all occurrences or narrow `start`..`end`",
						needle
					)));
				}

				let updated = if edit.all {
					region.replace(&needle, &rep)
				} else {
					region.replacen(&needle, &rep, 1)
				};

				let new_lines = if updated.is_empty() && rep.is_empty() && region == needle {
					vec![String::new()]
				} else {
					split_replacement(&updated)
				};

				ResolvedEdit {
					lo: s_line - 1,
					hi: e_line,
					new_lines,
				}
			}
			EditOp::InsertBefore => {
				if edit.end.is_some() {
					return Err(ToolExecutionError::other(
						"`end` must be omitted when `op` is 'insert_before'",
					));
				}
				let text = edit.replacement.as_deref().ok_or_else(|| {
					ToolExecutionError::other("'insert_before' requires `replacement` text")
				})?;
				let pos = match require_start()? {
					LineAnchor::Bof => 0,
					LineAnchor::Eof => lines.len(),
					concrete => concrete.resolve_line(&lines)? - 1,
				};
				ResolvedEdit {
					lo: pos,
					hi: pos,
					new_lines: split_replacement(text),
				}
			}
			EditOp::InsertAfter => {
				if edit.end.is_some() {
					return Err(ToolExecutionError::other(
						"`end` must be omitted when `op` is 'insert_after'",
					));
				}
				let text = edit.replacement.as_deref().ok_or_else(|| {
					ToolExecutionError::other("'insert_after' requires `replacement` text")
				})?;
				let pos = match require_start()? {
					LineAnchor::Bof => 0,
					LineAnchor::Eof => lines.len(),
					concrete => concrete.resolve_line(&lines)?,
				};
				ResolvedEdit {
					lo: pos,
					hi: pos,
					new_lines: split_replacement(text),
				}
			}
			EditOp::Delete => {
				if edit.replacement.as_deref().is_some_and(|r| !r.is_empty()) {
					return Err(ToolExecutionError::other(
						"`replacement` must be omitted when `op` is 'delete'",
					));
				}
				let s_line = require_start()?.resolve_line(&lines)?;
				let e_line = match edit.end {
					Some(e) => e.resolve_line(&lines)?,
					None => s_line,
				};
				if e_line < s_line {
					return Err(ToolExecutionError::other(format!(
						"edit `end` line ({e_line}) is before `start` line ({s_line})"
					)));
				}
				ResolvedEdit {
					lo: s_line - 1,
					hi: e_line,
					new_lines: Vec::new(),
				}
			}
			EditOp::Replace => match require_start()? {
				LineAnchor::Bof => {
					if let Some(e) = edit.end
						&& e != LineAnchor::Bof
					{
						return Err(ToolExecutionError::other(
							"when `start` is 'BOF', `end` must be omitted or 'BOF'",
						));
					}
					let text = edit.replacement.as_deref().ok_or_else(|| {
						ToolExecutionError::other(
							"'BOF' insertion requires `replacement` text",
						)
					})?;
					ResolvedEdit {
						lo: 0,
						hi: 0,
						new_lines: split_replacement(text),
					}
				}
				LineAnchor::Eof => {
					if let Some(e) = edit.end
						&& e != LineAnchor::Eof
					{
						return Err(ToolExecutionError::other(
							"when `start` is 'EOF', `end` must be omitted or 'EOF'",
						));
					}
					let text = edit.replacement.as_deref().ok_or_else(|| {
						ToolExecutionError::other(
							"'EOF' insertion requires `replacement` text",
						)
					})?;
					ResolvedEdit {
						lo: lines.len(),
						hi: lines.len(),
						new_lines: split_replacement(text),
					}
				}
				concrete => {
					let s_line = concrete.resolve_line(&lines)?;
					let e_line = match edit.end {
						Some(e) => e.resolve_line(&lines)?,
						None => s_line,
					};
					if e_line < s_line {
						return Err(ToolExecutionError::other(format!(
							"edit `end` line ({e_line}) is before `start` line ({s_line})"
						)));
					}
					let new_lines = match &edit.replacement {
						Some(text) => split_replacement(text),
						None => Vec::new(),
					};
					ResolvedEdit {
						lo: s_line - 1,
						hi: e_line,
						new_lines,
					}
				}
			},
		};

		resolved_edits.push(resolved);
	}

	resolved_edits.sort_by_key(|e| (e.lo, e.hi));

	for pair in resolved_edits.windows(2) {
		let a = &pair[0];
		let b = &pair[1];
		if a.hi > b.lo || (a.lo == b.lo && a.hi == b.hi) {
			return Err(ToolExecutionError::other(format!(
				"overlapping edits in `{file_label}` around lines {}..={}; combine or separate ranges",
				a.lo + 1,
				b.hi.max(1)
			)));
		}
	}

	let mut post_spans: Vec<(usize, usize)> = Vec::with_capacity(resolved_edits.len());
	let mut delta: isize = 0;
	for edit in &resolved_edits {
		let new_lo = (edit.lo as isize + delta) as usize;
		let new_hi = new_lo + edit.new_lines.len();
		post_spans.push((new_lo, new_hi));
		delta += edit.new_lines.len() as isize - (edit.hi - edit.lo) as isize;
	}

	let applied = resolved_edits.len();
	for edit in resolved_edits.into_iter().rev() {
		lines.splice(edit.lo..edit.hi, edit.new_lines);
	}

	let preview = build_post_edit_preview(&lines, &post_spans);

	let new_content = if lines.is_empty() {
		String::new()
	} else {
		let mut joined = lines.join(split.newline);
		if split.trailing_newline || was_empty {
			joined.push_str(split.newline);
		}
		joined
	};

	Ok(PatchOutcome {
		new_content,
		applied,
		total_lines: lines.len(),
		preview,
	})
}

pub(super) fn build_post_edit_preview(
	lines: &[String],
	post_spans: &[(usize, usize)],
) -> String {
	if lines.is_empty() {
		return "(file is now empty)".to_string();
	}

	let total = lines.len();
	let mut spans: Vec<(usize, usize)> = Vec::with_capacity(post_spans.len());
	for &(new_lo, new_hi) in post_spans {
		let first = new_lo + 1; // 0-based insertion point -> 1-based line
		if new_hi > new_lo {
			// Changed lines only: the freshly written range, with fresh hash anchors.
			spans.push((first, new_hi.min(total)));
		} else if first <= total {
			// Deletion: anchor the single line that shifted into the edit point.
			spans.push((first, first));
		}
	}
	spans.sort_unstable();

	let mut merged: Vec<(usize, usize)> = Vec::new();
	for (lo, hi) in spans {
		if let Some(prev) = merged.last_mut()
			&& lo <= prev.1 + 1
		{
			prev.1 = prev.1.max(hi);
		} else {
			merged.push((lo, hi));
		}
	}

	if merged.is_empty() {
		return "(no lines at edit anchors)".to_string();
	}
	merged
		.into_iter()
		.map(|(lo, hi)| format_numbered_range(lines, lo, hi))
		.filter(|block| !block.is_empty())
		.collect::<Vec<_>>()
		.join("\n...\n")
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::{fs_write::append_to_text, workspace::line_hash};

	fn anchor(line_no: usize, text: &str) -> LineAnchor {
		format!("{line_no}#{}", line_hash(text)).parse().unwrap()
	}

	#[test]
	fn line_edit_deserializes_typed_ops_aliases_and_empty_optional_anchors() {
		let h = line_hash("fn b() {}");
		let raw = json!({
			"file": "src/lib.rs",
			"edits": [
				{
					"op": "substitute",
					"start": format!("2#{h}"),
					"end": "",
					"find": "fn b",
					"replace": "pub fn b"
				},
				{
					"op": "append",
					"start": "",
					"replacement": "// eof"
				}
			]
		});
		let parsed: PatchLinesArgs = serde_json::from_value(raw).unwrap();
		assert_eq!(parsed.edits[0].op, EditOp::Sub);
		assert!(parsed.edits[0].end.is_none());
		assert_eq!(parsed.edits[1].op, EditOp::Append);
		assert!(parsed.edits[1].start.is_none());
	}

	#[test]
	fn patch_supports_insert_before_after_and_returns_fresh_anchors() {
		let orig = "fn a() {}\nfn b() {}\nfn c() {}\n";
		let edits = vec![
			LineEdit {
				op: EditOp::InsertBefore,
				start: Some(anchor(2, "fn b() {}")),
				replacement: Some("// before b".to_string()),
				..Default::default()
			},
			LineEdit {
				op: EditOp::InsertAfter,
				start: Some(anchor(2, "fn b() {}")),
				replacement: Some("// after b".to_string()),
				..Default::default()
			},
		];

		let out = apply_edits_to_text(orig, &edits, "test.rs").unwrap();
		assert_eq!(
			out.new_content,
			"fn a() {}\n// before b\nfn b() {}\n// after b\nfn c() {}\n"
		);
		assert_eq!(out.total_lines, 5);
		// Preview contains only the two freshly anchored changed lines, not context.
		assert!(
			out.preview
				.contains(&format!("2#{}|// before b", line_hash("// before b")))
		);
		assert!(
			out.preview
				.contains(&format!("4#{}|// after b", line_hash("// after b")))
		);
		assert!(!out.preview.contains("fn c()"));
		assert!(!out.preview.contains("fn a()"));
	}

	#[test]
	fn post_edit_preview_excludes_surrounding_context() {
		let lines = (1..=40).map(|n| format!("line {}", n)).collect::<Vec<_>>();
		let post_spans = [(19, 20)]; // 0-based half-open: only line 20 changed
		let preview = build_post_edit_preview(&lines, &post_spans);
		assert!(preview.contains(&format!("20#{}|line 20", line_hash("line 20"))));
		assert!(!preview.contains("19#"));
		assert!(!preview.contains("21#"));
		assert!(!preview.contains("line 19"));
		let changed_bytes = preview.len();
		let context_bytes: usize = [18usize, 19, 21, 22]
			.iter()
			.map(|n| {
				let text = format!("line {}", n);
				format!("{}#{}|{}", n, line_hash(&text), text).len() + 1
			})
			.sum();
		let old_style_bytes = changed_bytes + context_bytes;
		println!(
			"patch preview reduction: old_style={old_style_bytes}B changed_only={changed_bytes}B"
		);
		assert!(changed_bytes < old_style_bytes);
	}

	#[test]
	fn patch_supports_sub_micro_edits_and_scoped_replace_all() {
		let orig = "\t\tpub fn compute(cost: f64) -> f64 {\n\t\t\tcost * 1.1 + cost\n\t\t}\n";
		let edits = vec![
			LineEdit {
				op: EditOp::Sub,
				start: Some(anchor(1, "\t\tpub fn compute(cost: f64) -> f64 {")),
				find: Some("pub fn".to_string()),
				replace: Some("pub(crate) fn".to_string()),
				..Default::default()
			},
			LineEdit {
				op: EditOp::Sub,
				start: Some(anchor(2, "\t\t\tcost * 1.1 + cost")),
				find: Some("cost".to_string()),
				replace: Some("spend".to_string()),
				all: true,
				..Default::default()
			},
		];

		let out = apply_edits_to_text(orig, &edits, "micro.rs").unwrap();
		assert_eq!(
			out.new_content,
			"\t\tpub(crate) fn compute(cost: f64) -> f64 {\n\t\t\tspend * 1.1 + spend\n\t\t}\n"
		);

		let ambiguous = vec![LineEdit {
			op: EditOp::Sub,
			start: Some(anchor(2, "\t\t\tcost * 1.1 + cost")),
			find: Some("cost".to_string()),
			replace: Some("spend".to_string()),
			all: false,
			..Default::default()
		}];
		assert!(apply_edits_to_text(orig, &ambiguous, "micro.rs").is_err());
	}

	#[test]
	fn patch_supports_zero_anchor_append_and_append_to_text_helper() {
		let orig = "line 1\nline 2";
		let appended = append_to_text(orig, "line 3\nline 4", true);
		assert_eq!(appended.new_content, "line 1\nline 2\nline 3\nline 4\n");
		assert_eq!(appended.total_lines, 4);
		assert!(
			appended
				.preview
				.contains(&format!("4#{}|line 4", line_hash("line 4")))
		);

		let patch_append = vec![LineEdit {
			op: EditOp::Append,
			replacement: Some("tail line".to_string()),
			..Default::default()
		}];
		let out = apply_edits_to_text("head\n", &patch_append, "tail.txt").unwrap();
		assert_eq!(out.new_content, "head\ntail line\n");
	}

	#[test]
	fn patch_supports_delete_replace_bof_eof_and_rejects_overlaps() {
		let orig = "one\ntwo\nthree\nfour\n";
		let edits = vec![
			LineEdit {
				op: EditOp::Delete,
				start: Some(anchor(1, "one")),
				..Default::default()
			},
			LineEdit {
				op: EditOp::Replace,
				start: Some(anchor(3, "three")),
				end: Some(anchor(4, "four")),
				replacement: Some("THREE_FOUR".to_string()),
				..Default::default()
			},
		];
		let out = apply_edits_to_text(orig, &edits, "test.txt").unwrap();
		assert_eq!(out.new_content, "two\nTHREE_FOUR\n");

		let overlap = vec![
			LineEdit {
				op: EditOp::Replace,
				start: Some(anchor(1, "one")),
				replacement: Some("a".to_string()),
				..Default::default()
			},
			LineEdit {
				op: EditOp::Delete,
				start: Some(anchor(1, "one")),
				..Default::default()
			},
		];
		assert!(apply_edits_to_text(orig, &overlap, "test.txt").is_err());
	}

	#[test]
	fn patch_args_deserialize_verify_and_rollback_flags() {
		let raw = json!({
			"file": "src/lib.rs",
			"edits": [],
			"verify": true,
			"rollback_on_failure": false
		});
		let parsed: PatchLinesArgs = serde_json::from_value(raw).unwrap();
		assert_eq!(parsed.verify, Some(true));
		assert_eq!(parsed.rollback_on_failure, Some(false));
	}

	#[test]
	fn patch_args_deserialize_compact_flag() {
		let raw = json!({
			"file": "src/lib.rs",
			"edits": [],
			"compact": true
		});
		let parsed: PatchLinesArgs = serde_json::from_value(raw).unwrap();
		assert_eq!(parsed.compact, Some(true));
	}

	#[test]
	fn patch_args_deserialize_dry_run_flag() {
		let raw = json!({
			"file": "src/lib.rs",
			"edits": [],
			"dry_run": true
		});
		let parsed: PatchLinesArgs = serde_json::from_value(raw).unwrap();
		assert_eq!(parsed.dry_run, Some(true));
	}

	#[tokio::test]
	async fn patch_lines_dry_run_does_not_modify_disk() {
		let dir = std::path::PathBuf::from("target/test_patch_dry_run");
		let _ = fs::create_dir_all(&dir);
		let file_path = dir.join("dry_test.txt");
		fs::write(&file_path, "line 1\nline 2\n").unwrap();

		let rel = display_relative(&file_path);
		let args = PatchLinesArgs {
			file: rel,
			edits: vec![LineEdit {
				op: EditOp::Replace,
				start: Some(anchor(2, "line 2")),
				end: None,
				replacement: Some("line 2 modified".to_string()),
				find: None,
				replace: None,
				all: false,
			}],
			expected_rev: None,
			verify: Some(false),
			rollback_on_failure: None,
			compact: Some(false),
			dry_run: Some(true),
		};

		let result = patch_lines_exec(args).await.unwrap();
		assert!(result.contains("patch_lines (dry run): would apply 1 edit"));
		assert!(result.contains("dry run: file was not modified on disk"));
		let old_rev = content_revision("line 1\nline 2\n");
		let new_rev = content_revision("line 1\nline 2 modified\n");
		assert!(result.contains(&format!("rev={old_rev}->{new_rev}; prospective only")));

		// File on disk must remain strictly untouched
		let content_on_disk = fs::read_to_string(&file_path).unwrap();
		assert_eq!(content_on_disk, "line 1\nline 2\n");

		let _ = fs::remove_file(&file_path);
	}

	#[test]
	fn patch_schema_advertises_expected_rev_and_revision_reporting() {
		use rig::tool::Tool;
		let schema = PatchLines.parameters();
		assert_eq!(
			schema["properties"]["expected_rev"]["type"],
			json!("string")
		);
		let required = schema["required"].as_array().expect("required array");
		assert!(required.iter().all(|v| v != "expected_rev"));
		assert!(PatchLines.description().contains("expected_rev"));
	}

	#[test]
	fn patch_args_deserialize_expected_rev_when_present_or_absent() {
		let parsed: PatchLinesArgs = serde_json::from_value(json!({
			"file": "src/lib.rs",
			"edits": [],
			"expected_rev": "abc123"
		}))
		.unwrap();
		assert_eq!(parsed.expected_rev.as_deref(), Some("abc123"));
		let absent: PatchLinesArgs =
			serde_json::from_value(json!({"file": "f", "edits": []})).unwrap();
		assert_eq!(absent.expected_rev, None);
	}

	#[test]
	fn preflight_identity_messages_distinguish_rollback_from_retained_edit() {
		let rolled_back = preflight_rollback_identity("aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbb");
		assert!(rolled_back.contains("restored rev=aaaaaaaaaaaaaaaa"));
		assert!(rolled_back.contains("prospective rev=bbbbbbbbbbbbbbbb discarded"));
		let retained = preflight_retained_identity("bbbbbbbbbbbbbbbb");
		assert!(retained.contains("edit retained at rev=bbbbbbbbbbbbbbbb"));
		assert!(retained.contains("verification pending"));
	}

	#[tokio::test]
	async fn expected_rev_mismatch_rejects_even_dry_run_without_mutating() {
		use crate::loop_v1::tools::workspace::WORKSPACE_ROOT;
		use std::{
			fs,
			sync::atomic::{AtomicUsize, Ordering},
		};
		static NEXT_SANDBOX: AtomicUsize = AtomicUsize::new(1);
		let id = NEXT_SANDBOX.fetch_add(1, Ordering::Relaxed);
		let rel_dir = format!("target/tool_test_rev_guard_{}_{}", std::process::id(), id);
		let abs_dir = WORKSPACE_ROOT.join(&rel_dir);
		fs::create_dir_all(&abs_dir).unwrap();
		let file_path = abs_dir.join("guard.txt");
		let original = "line 1\nline 2\n";
		fs::write(&file_path, original).unwrap();
		let rel = display_relative(&file_path);
		let edits = vec![LineEdit {
			op: EditOp::Replace,
			start: Some(anchor(2, "line 2")),
			replacement: Some("line 2 edited".into()),
			..Default::default()
		}];
		let current = content_revision(original);

		let stale = PatchLinesArgs {
			file: rel.clone(),
			edits: edits.clone(),
			expected_rev: Some("0000000000000000".into()),
			dry_run: Some(true),
			compact: Some(true),
			..Default::default()
		};
		let err = patch_lines_exec(stale).await.unwrap_err().to_string();
		assert!(err.contains("0000000000000000"), "{err}");
		assert!(err.contains(&current), "{err}");
		assert!(err.contains("re-read"), "{err}");
		assert_eq!(fs::read_to_string(&file_path).unwrap(), original);

		// Empty/whitespace expected_rev follows the usual optional-arg convention = omitted.
		let blank = PatchLinesArgs {
			file: rel,
			edits,
			expected_rev: Some("   ".into()),
			dry_run: Some(true),
			compact: Some(true),
			..Default::default()
		};
		let out = patch_lines_exec(blank).await.unwrap();
		assert!(out.contains(&format!("rev={current}")), "{out}");
		assert_eq!(fs::read_to_string(&file_path).unwrap(), original);

		fs::remove_dir_all(&abs_dir).unwrap();
	}

	#[tokio::test]
	async fn patch_reports_old_to_new_rev_and_compact_keeps_identity() {
		use crate::loop_v1::tools::workspace::WORKSPACE_ROOT;
		use std::{
			fs,
			sync::atomic::{AtomicUsize, Ordering},
		};
		static NEXT_SANDBOX: AtomicUsize = AtomicUsize::new(1);
		let id = NEXT_SANDBOX.fetch_add(1, Ordering::Relaxed);
		let rel_dir = format!("target/tool_test_rev_success_{}_{}", std::process::id(), id);
		let abs_dir = WORKSPACE_ROOT.join(&rel_dir);
		fs::create_dir_all(&abs_dir).unwrap();
		let file_path = abs_dir.join("success.txt");
		let original = "line 1\nline 2\n";
		let updated = "line 1\nline 2 edited\n";
		fs::write(&file_path, original).unwrap();
		let rel = display_relative(&file_path);
		let old_rev = content_revision(original);
		let new_rev = content_revision(updated);
		let edits = vec![LineEdit {
			op: EditOp::Replace,
			start: Some(anchor(2, "line 2")),
			replacement: Some("line 2 edited".into()),
			..Default::default()
		}];

		let args = PatchLinesArgs {
			file: rel.clone(),
			edits: edits.clone(),
			expected_rev: Some(old_rev.clone()),
			compact: Some(true),
			..Default::default()
		};
		let out = patch_lines_exec(args).await.unwrap();
		assert!(out.contains(&format!("rev={old_rev}->{new_rev}")), "{out}");
		assert!(!out.contains("1#"), "compact must suppress previews: {out}");
		assert_eq!(fs::read_to_string(&file_path).unwrap(), updated);

		let stale = PatchLinesArgs {
			file: rel,
			edits,
			expected_rev: Some(old_rev),
			..Default::default()
		};
		assert!(patch_lines_exec(stale).await.is_err());
		assert_eq!(fs::read_to_string(&file_path).unwrap(), updated);

		fs::remove_dir_all(&abs_dir).unwrap();
	}
}
