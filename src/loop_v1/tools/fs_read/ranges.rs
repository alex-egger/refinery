//! Multi-span range parsing, multi-symbol resolution, and `LINE#HASH|text` response formatting.

use core::result::Result;

use rig::tool::ToolExecutionError;
use serde::Deserialize;

use crate::loop_v1::tools::{
	outline::{find_multi_symbol_spans, summarize_remaining_symbols},
	workspace::{content_revision, line_hash, split_file_lines},
};

const DEFAULT_READ_MAX_LINES: usize = 80;
/// Maximum distinct symbol queries accepted by one `read_file` call (`symbol` + `symbols`).
const MAX_SYMBOL_QUERIES: usize = 12;

/// Flexible `serde` multi-span selector accepting compact strings (`"1-25, -20"`),
/// numeric pairs (`[[1, 25], [-20, -1]]`), or string lists (`["1-25", "-20"]`).
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum RangesInput {
	Text(String),
	Pairs(Vec<(isize, isize)>),
	Tokens(Vec<String>),
}

impl RangesInput {
	pub(super) fn resolve(
		&self,
		total_lines: usize,
	) -> Result<Vec<(usize, usize)>, ToolExecutionError> {
		match self {
			Self::Text(s) => parse_ranges_spec(s, total_lines),
			Self::Tokens(items) => parse_ranges_spec(&items.join(","), total_lines),
			Self::Pairs(pairs) => {
				if pairs.is_empty() {
					return Err(ToolExecutionError::other("`ranges` list must not be empty"));
				}
				let mut out = Vec::with_capacity(pairs.len());
				for &(a, b) in pairs {
					let lo = resolve_signed_bound(a, total_lines)?;
					let hi = resolve_signed_bound(b, total_lines)?;
					if hi < lo {
						return Err(ToolExecutionError::other(format!(
							"invalid range [{a}, {b}]: resolved end ({hi}) is before start ({lo})"
						)));
					}
					out.push((lo, hi));
				}
				Ok(out)
			}
		}
	}

	pub(super) fn is_non_empty(&self) -> bool {
		match self {
			Self::Text(s) => !s.trim().is_empty(),
			Self::Pairs(p) => !p.is_empty(),
			Self::Tokens(t) => t.iter().any(|s| !s.trim().is_empty()),
		}
	}
}

/// Strongly-typed `serde` arguments for [`super::ReadFile`].
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ReadFileArgs {
	#[serde(default)]
	pub file: Option<String>,
	#[serde(default)]
	pub files: Option<Vec<String>>,
	#[serde(default)]
	pub start_line: Option<usize>,
	#[serde(default)]
	pub end_line: Option<usize>,
	#[serde(default)]
	pub ranges: Option<RangesInput>,
	#[serde(default)]
	pub tail: Option<usize>,
	#[serde(default)]
	pub symbol: Option<String>,
	#[serde(default)]
	pub symbols: Option<Vec<String>>,
}

pub(super) fn format_read_file_response(
	rel_file: &str,
	raw: &str,
	is_markdown: bool,
	args: &ReadFileArgs,
) -> Result<String, ToolExecutionError> {
	let split = split_file_lines(raw);
	let rev = content_revision(raw);
	let total_lines = split.lines.len();

	if total_lines == 0 {
		return Ok(format!("file: {rel_file} (0L, empty) rev={rev}"));
	}

	let (sym_queries, symbols_truncated) = collect_symbol_queries(args);
	let mut truncated_at: Option<usize> = None;
	let raw_spans: Vec<(usize, usize)> = if !sym_queries.is_empty() {
		find_multi_symbol_spans(&split.lines, is_markdown, &sym_queries)
			.map_err(ToolExecutionError::other)?
	} else if let Some(ranges) = args.ranges.as_ref().filter(|r| r.is_non_empty()) {
		ranges.resolve(total_lines)?
	} else if let Some(n) = args.tail {
		if n == 0 {
			return Err(ToolExecutionError::other("`tail` must be >= 1"));
		}
		let lo = total_lines.saturating_sub(n - 1).max(1);
		vec![(lo, total_lines)]
	} else {
		let start = args.start_line.unwrap_or(1);
		if start == 0 {
			return Err(ToolExecutionError::other(
				"`start_line` is 1-based and must be >= 1",
			));
		}
		if start > total_lines {
			return Err(ToolExecutionError::other(format!(
				"`start_line` ({start}) exceeds total_lines ({total_lines}) in '{rel_file}'"
			)));
		}

		let end = match args.end_line {
			Some(e) => {
				if e < start {
					return Err(ToolExecutionError::other(format!(
						"`end_line` ({e}) must be >= `start_line` ({start})"
					)));
				}
				e.min(total_lines)
			}
			None => {
				let cap = start.saturating_add(DEFAULT_READ_MAX_LINES - 1);
				if total_lines > cap {
					truncated_at = Some(cap);
				}
				cap.min(total_lines)
			}
		};
		vec![(start, end)]
	};

	let merged = merge_line_spans(raw_spans);
	let span_desc = merged
		.iter()
		.map(|(lo, hi)| {
			if lo == hi {
				format!("{lo}")
			} else {
				format!("{lo}..{hi}")
			}
		})
		.collect::<Vec<_>>()
		.join(", ");

	let mut hints: Vec<String> = Vec::new();
	if truncated_at.is_some() {
		hints.push("truncated; pass symbol, ranges, tail, or start_line/end_line".to_string());
	}
	if symbols_truncated {
		hints.push(format!(
			"symbol queries truncated at {MAX_SYMBOL_QUERIES}; narrow `symbols`"
		));
	}
	let trunc_note = if hints.is_empty() {
		String::new()
	} else {
		format!(" [{}]", hints.join("; "))
	};

	let blocks: Vec<String> = merged
		.iter()
		.map(|&(lo, hi)| {
			(lo..=hi)
				.map(|n| {
					let line = split.lines[n - 1];
					format!("{n}#{}|{line}", line_hash(line))
				})
				.collect::<Vec<_>>()
				.join("\n")
		})
		.collect();

	let mut out = format!(
		"file: {rel_file} (lines {span_desc} of {total_lines}) rev={rev}{trunc_note}\n{}",
		blocks.join("\n...\n")
	);

	if let Some(cap) = truncated_at
		&& let Some(rem_summary) = summarize_remaining_symbols(&split.lines, is_markdown, cap)
	{
		out.push('\n');
		out.push_str(&rem_summary);
	}

	Ok(out)
}

/// Collect distinct symbol queries in first-seen order, capped at [`MAX_SYMBOL_QUERIES`].
/// Returns `(queries, truncated)` so callers can surface an explicit truncation hint.
fn collect_symbol_queries(args: &ReadFileArgs) -> (Vec<String>, bool) {
	let mut out: Vec<String> = Vec::new();
	let mut truncated = false;
	let mut add = |t: &str| {
		if out.iter().any(|x| x == t) {
			return;
		}
		if out.len() == MAX_SYMBOL_QUERIES {
			truncated = true;
			return;
		}
		out.push(t.to_string());
	};
	if let Some(raw) = args.symbol.as_deref() {
		for part in raw.split(',') {
			let t = part.trim();
			if !t.is_empty() {
				add(t);
			}
		}
	}
	if let Some(list) = &args.symbols {
		for item in list {
			let t = item.trim();
			if !t.is_empty() {
				add(t);
			}
		}
	}
	(out, truncated)
}

fn resolve_signed_bound(
	bound: isize,
	total_lines: usize,
) -> Result<usize, ToolExecutionError> {
	if bound == 0 {
		return Err(ToolExecutionError::other(
			"line numbers in `ranges` cannot be 0 (use 1-based positive or negative EOF offsets)",
		));
	}
	if bound > 0 {
		Ok((bound as usize).min(total_lines))
	} else {
		let offset = bound.unsigned_abs();
		Ok(total_lines.saturating_add(1).saturating_sub(offset).max(1))
	}
}

fn parse_ranges_spec(
	spec: &str,
	total_lines: usize,
) -> Result<Vec<(usize, usize)>, ToolExecutionError> {
	let mut out = Vec::new();
	for part in spec.split(',') {
		let token = part.trim();
		if token.is_empty() {
			continue;
		}

		if let Some((lhs, rhs)) = token.split_once("..=").or_else(|| token.split_once("..")) {
			let lo = resolve_bound(lhs.trim(), total_lines)?;
			let hi = resolve_bound(rhs.trim(), total_lines)?;
			if hi < lo {
				return Err(ToolExecutionError::other(format!(
					"invalid range '{token}': end ({hi}) is before start ({lo})"
				)));
			}
			out.push((lo, hi));
			continue;
		}

		if let Some(rest) = token.strip_prefix('-') {
			let n: usize = rest.trim().parse().map_err(|_| {
				ToolExecutionError::other(format!(
					"invalid range token '{token}': expected e.g. '1-25', '-20', or '-30..-1'"
				))
			})?;
			if n == 0 {
				return Err(ToolExecutionError::other(
					"negative tail count in `ranges` must not be 0",
				));
			}
			let lo = total_lines.saturating_sub(n - 1).max(1);
			out.push((lo, total_lines));
			continue;
		}

		if let Some((lhs, rhs)) = token.split_once('-') {
			let lo = resolve_bound(lhs.trim(), total_lines)?;
			let hi = resolve_bound(rhs.trim(), total_lines)?;
			if hi < lo {
				return Err(ToolExecutionError::other(format!(
					"invalid range '{token}': end ({hi}) is before start ({lo})"
				)));
			}
			out.push((lo, hi));
		} else {
			let single = resolve_bound(token, total_lines)?;
			out.push((single, single));
		}
	}

	if out.is_empty() {
		return Err(ToolExecutionError::other(
			"`ranges` contained no valid spans",
		));
	}
	Ok(out)
}

fn resolve_bound(raw: &str, total_lines: usize) -> Result<usize, ToolExecutionError> {
	if let Some(neg_str) = raw.strip_prefix('-') {
		let offset: usize = neg_str.parse().map_err(|_| {
			ToolExecutionError::other(format!("invalid negative line bound '{raw}'"))
		})?;
		if offset == 0 {
			return Err(ToolExecutionError::other("line bound '-0' is invalid"));
		}
		Ok(total_lines.saturating_add(1).saturating_sub(offset).max(1))
	} else {
		let n: usize = raw.parse().map_err(|_| {
			ToolExecutionError::other(format!("invalid 1-based line bound '{raw}'"))
		})?;
		if n == 0 {
			return Err(ToolExecutionError::other("line numbers are 1-based (>= 1)"));
		}
		Ok(n.min(total_lines))
	}
}

fn merge_line_spans(mut spans: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
	spans.sort_by_key(|&(lo, hi)| (lo, hi));
	let mut merged: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
	for (lo, hi) in spans {
		if let Some(prev) = merged.last_mut()
			&& lo <= prev.1 + 1
		{
			prev.1 = prev.1.max(hi);
		} else {
			merged.push((lo, hi));
		}
	}
	merged
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	#[test]
	fn default_read_is_bounded_but_explicit_ranges_remain_unrestricted() {
		let text = (1..=200)
			.map(|line| format!("line {line}"))
			.collect::<Vec<_>>()
			.join("\n");
		let default_out =
			format_read_file_response("large.txt", &text, false, &ReadFileArgs::default())
				.unwrap();
		assert!(default_out.starts_with("file: large.txt (lines 1..80 of 200)"));
		assert!(!default_out.contains("81#"));

		let explicit = format_read_file_response(
			"large.txt",
			&text,
			false,
			&ReadFileArgs {
				end_line: Some(200),
				..Default::default()
			},
		)
		.unwrap();
		assert!(explicit.starts_with("file: large.txt (lines 1..200 of 200)"));
	}

	#[test]
	fn read_headers_carry_full_content_revision_for_ranges_symbols_and_empty() {
		let src =
			"use std::io;\n\n/// Greet helper\npub fn greet() {\n    println!(\"hi\");\n}\n";
		let rev = format!("rev={}", content_revision(src));
		let range_out = format_read_file_response(
			"lib.rs",
			src,
			false,
			&ReadFileArgs {
				ranges: Some(RangesInput::Text("1-1, -2".into())),
				..Default::default()
			},
		)
		.unwrap();
		assert!(range_out.starts_with(&format!("file: lib.rs (lines 1, 5..6 of 6) {rev}\n")));

		let sym_out = format_read_file_response(
			"lib.rs",
			src,
			false,
			&ReadFileArgs {
				symbol: Some("greet".into()),
				..Default::default()
			},
		)
		.unwrap();
		assert!(sym_out.starts_with("file: lib.rs (lines "));
		assert!(sym_out.contains(&rev));

		// Identical selected lines but different unselected content must yield different revs.
		let changed = src.replace("hi", "bye");
		let span_args = ReadFileArgs {
			ranges: Some(RangesInput::Text("1-2".into())),
			..Default::default()
		};
		let a = format_read_file_response("lib.rs", src, false, &span_args).unwrap();
		let b = format_read_file_response("lib.rs", &changed, false, &span_args).unwrap();
		assert!(a.contains(&format!("rev={}", content_revision(src))));
		assert!(b.contains(&format!("rev={}", content_revision(&changed))));
		assert_ne!(a, b);

		let empty =
			format_read_file_response("empty.txt", "", false, &ReadFileArgs::default())
				.unwrap();
		assert_eq!(
			empty,
			format!("file: empty.txt (0L, empty) rev={}", content_revision(""))
		);
	}

	#[test]
	fn read_file_supports_single_spans_and_validates_bounds() {
		let text = "alpha\nbeta\ngamma\n";
		let out = format_read_file_response(
			"demo.txt",
			text,
			false,
			&ReadFileArgs {
				start_line: Some(2),
				end_line: Some(3),
				..Default::default()
			},
		)
		.unwrap();
		assert!(out.starts_with(&format!(
			"file: demo.txt (lines 2..3 of 3) rev={}\n",
			content_revision(text)
		)));
		assert!(out.contains(&format!("2#{}|beta\n3#", line_hash("beta"))));

		for bad in [
			ReadFileArgs {
				start_line: Some(0),
				..Default::default()
			},
			ReadFileArgs {
				start_line: Some(4),
				..Default::default()
			},
			ReadFileArgs {
				start_line: Some(3),
				end_line: Some(1),
				..Default::default()
			},
		] {
			assert!(format_read_file_response("demo.txt", text, false, &bad).is_err());
		}
	}

	#[test]
	fn read_file_supports_serde_untagged_ranges_tail_and_multi_symbol_lookup() {
		let src = "use std::io;\n\n/// Greet helper\npub fn greet() {\n    println!(\"hi\");\n}\n\nfn tail_one() {}\nfn tail_two() {}\n";

		let str_args: ReadFileArgs = serde_json::from_value(json!({
			"file": "lib.rs",
			"ranges": "1-1, -2"
		}))
		.unwrap();
		let multi = format_read_file_response("lib.rs", src, false, &str_args).unwrap();
		assert!(multi.contains("lines 1, 8..9 of 9"));
		assert!(multi.contains("\n...\n"));
		assert!(multi.contains("|fn tail_two() {}"));

		let pair_args: ReadFileArgs = serde_json::from_value(json!({
			"file": "lib.rs",
			"ranges": [[1, 1], [-2, -1]]
		}))
		.unwrap();
		let pair_multi = format_read_file_response("lib.rs", src, false, &pair_args).unwrap();
		assert_eq!(multi, pair_multi);

		let tail = format_read_file_response(
			"lib.rs",
			src,
			false,
			&ReadFileArgs {
				tail: Some(2),
				..Default::default()
			},
		)
		.unwrap();
		assert!(tail.contains("lines 8..9 of 9"));

		let multi_sym = format_read_file_response(
			"lib.rs",
			src,
			false,
			&ReadFileArgs {
				symbol: Some("greet, tail_two".to_string()),
				..Default::default()
			},
		)
		.unwrap();
		assert!(multi_sym.contains("lines 3..6, 9 of 9"));
	}

	#[test]
	fn symbol_queries_are_deduped_capped_and_hinted() {
		let names = (0..15).map(|n| format!("f{}", n)).collect::<Vec<_>>();
		let args = ReadFileArgs {
			symbol: Some(names.join(",")),
			..Default::default()
		};
		let (queries, truncated) = collect_symbol_queries(&args);
		assert_eq!(queries.len(), MAX_SYMBOL_QUERIES);
		assert_eq!(queries[0], "f0");
		assert_eq!(queries.last().unwrap(), "f11");
		assert!(truncated);

		let src = (0..=20)
			.map(|n| "fn f".to_owned() + &n.to_string() + "() {}")
			.collect::<Vec<_>>()
			.join("\n");
		let out = format_read_file_response("many.rs", &src, false, &args).unwrap();
		assert!(out.contains("symbol queries truncated at 12"));

		let small = ReadFileArgs {
			symbol: Some("alpha,beta,alpha".to_string()),
			symbols: Some(vec![" beta ".into(), "gamma".into()]),
			..Default::default()
		};
		let (queries, truncated) = collect_symbol_queries(&small);
		assert_eq!(queries, vec!["alpha", "beta", "gamma"]);
		assert!(!truncated);
	}
}
