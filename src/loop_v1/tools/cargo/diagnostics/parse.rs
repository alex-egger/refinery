//! The `rustc` NDJSON diagnostic parser with `(severity, code, file)` grouping and live
//! `LINE#HASH` anchors, plus `cargo test` summary, failed-name, and panic-anchor extraction.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::loop_v1::tools::workspace::read_workspace_anchored_line;

pub(super) const MAX_SAMPLES_PER_DIAG_GROUP: usize = 3;
pub(super) const MAX_PANIC_ANCHORS: usize = 8;
pub(super) const MAX_FAILED_TEST_NAMES: usize = 12;

#[derive(Debug, Deserialize)]
#[serde(tag = "reason", rename_all = "kebab-case")]
enum CargoJsonFrame {
	CompilerMessage {
		message: RustcDiagnostic,
	},
	#[serde(other)]
	Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum DiagnosticLevel {
	Error,
	#[serde(alias = "error: internal compiler error")]
	Ice,
	Warning,
	FailureNote,
	Note,
	Help,
	#[serde(other)]
	Other,
}

#[derive(Debug, Clone, Deserialize)]
struct DiagnosticCode {
	code: String,
}

#[derive(Debug, Clone, Deserialize)]
struct DiagnosticSpan {
	file_name: String,
	line_start: usize,
	column_start: usize,
	is_primary: bool,
	#[serde(default)]
	label: Option<String>,
	#[serde(default)]
	suggested_replacement: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct RustcDiagnostic {
	level: DiagnosticLevel,
	message: String,
	#[serde(default)]
	code: Option<DiagnosticCode>,
	#[serde(default)]
	spans: Vec<DiagnosticSpan>,
	#[serde(default)]
	children: Vec<RustcDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DiagDedupKey {
	is_error: bool,
	code: Option<String>,
	message: String,
	file: String,
	line: usize,
	col: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum GroupCodeKey {
	Coded(String),
	Uncoded(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DiagGroupKey {
	is_error: bool,
	code_key: GroupCodeKey,
	file: String,
}

struct ResolvedDiagSample {
	diag: RustcDiagnostic,
	display_file: String,
	anchored_line: Option<String>,
	line_start: usize,
	col_start: usize,
	label: Option<String>,
}

struct DiagGroup {
	is_error: bool,
	code: Option<String>,
	display_file: String,
	samples: Vec<ResolvedDiagSample>,
}

#[derive(Debug, Default, Clone)]
pub struct ParsedCheckReport {
	pub errors: usize,
	pub warnings: usize,
	pub entries: Vec<String>,
	pub omitted_samples: usize,
}

/// Parse NDJSON lines from `cargo check/clippy --message-format=json`, deduplicate exact repeats
/// across `--all-targets` (`lib` + `test` + `bin`), group repeated diagnostics by
/// `(severity, code, file)` with errors prioritized before warnings, and attach live `LINE#HASH|code` anchors.
pub fn parse_cargo_json_diagnostics(stdout: &str) -> ParsedCheckReport {
	let mut report = ParsedCheckReport::default();
	let mut seen = HashSet::new();
	let mut group_index: HashMap<DiagGroupKey, usize> = HashMap::new();
	let mut groups: Vec<DiagGroup> = Vec::new();

	for raw_line in stdout.lines() {
		let trimmed = raw_line.trim();
		if !trimmed.starts_with('{') {
			continue;
		}
		let Ok(CargoJsonFrame::CompilerMessage { message: diag }) =
			serde_json::from_str::<CargoJsonFrame>(trimmed)
		else {
			continue;
		};

		let is_error = matches!(diag.level, DiagnosticLevel::Error | DiagnosticLevel::Ice);
		let is_warning = diag.level == DiagnosticLevel::Warning;
		if !is_error && !is_warning {
			continue;
		}

		if diag.spans.is_empty()
			&& (diag.message.starts_with("aborting due to ")
				|| diag.message.ends_with(" emitted"))
		{
			continue;
		}

		let primary = diag
			.spans
			.iter()
			.find(|s| s.is_primary)
			.or_else(|| diag.spans.first());

		let code_opt = diag.code.as_ref().map(|c| c.code.clone());
		let raw_file = primary.map(|s| s.file_name.clone()).unwrap_or_default();
		let line_start = primary.map(|s| s.line_start).unwrap_or(0);
		let col_start = primary.map(|s| s.column_start).unwrap_or(0);

		let dedup_key = DiagDedupKey {
			is_error,
			code: code_opt.clone(),
			message: diag.message.clone(),
			file: raw_file.clone(),
			line: line_start,
			col: col_start,
		};
		if !seen.insert(dedup_key) {
			continue;
		}

		if is_error {
			report.errors += 1;
		} else {
			report.warnings += 1;
		}

		let (display_file, anchored_line) = if let Some(span) = primary {
			if let Some((rel_path, anchored)) =
				read_workspace_anchored_line(&span.file_name, span.line_start)
			{
				(rel_path, Some(anchored))
			} else {
				(span.file_name.clone(), None)
			}
		} else {
			(String::new(), None)
		};

		let label = primary
			.and_then(|s| s.label.as_deref())
			.map(str::trim)
			.filter(|s| !s.is_empty())
			.map(str::to_string);

		let group_key = DiagGroupKey {
			is_error,
			code_key: match &code_opt {
				Some(code) => GroupCodeKey::Coded(code.clone()),
				None => GroupCodeKey::Uncoded(diag.message.clone()),
			},
			file: display_file.clone(),
		};

		let sample = ResolvedDiagSample {
			diag,
			display_file: display_file.clone(),
			anchored_line,
			line_start,
			col_start,
			label,
		};

		if let Some(&idx) = group_index.get(&group_key) {
			groups[idx].samples.push(sample);
		} else {
			let idx = groups.len();
			group_index.insert(group_key, idx);
			groups.push(DiagGroup {
				is_error,
				code: code_opt,
				display_file,
				samples: vec![sample],
			});
		}
	}

	// Prioritize error groups ahead of warning groups while preserving first-seen order within each.
	for want_error in [true, false] {
		for group in groups.iter().filter(|g| g.is_error == want_error) {
			let (rendered, omitted) = format_diagnostic_group(group);
			report.omitted_samples += omitted;
			report.entries.push(rendered);
		}
	}

	report
}

fn append_help_lines(lines: &mut Vec<String>, diag: &RustcDiagnostic) {
	for child in &diag.children {
		if child.level == DiagnosticLevel::Help {
			let suggestion = child
				.spans
				.iter()
				.find_map(|s| s.suggested_replacement.as_deref())
				.map(str::trim)
				.filter(|s| !s.is_empty() && !s.contains('\n'));
			if let Some(repl) = suggestion {
				lines.push(format!("      help: {}: `{repl}`", child.message));
			} else {
				lines.push(format!("      help: {}", child.message));
			}
		}
	}
}

fn format_single_sample(
	sample: &ResolvedDiagSample,
	code: Option<&str>,
	is_error: bool,
) -> String {
	let icon = if is_error { "✗ error" } else { "⚠ warning" };
	let code_str = code.map(|c| format!("[{c}]")).unwrap_or_default();
	let mut lines = vec![format!("{icon}{code_str}: {}", sample.diag.message)];

	if !sample.display_file.is_empty() {
		lines.push(format!(
			"  --> {}:{}:{}",
			sample.display_file, sample.line_start, sample.col_start
		));
		if let Some(anchored) = &sample.anchored_line {
			lines.push(format!("  {anchored}"));
		}
		if let Some(lbl) = &sample.label {
			lines.push(format!("      label: {lbl}"));
		}
	}

	append_help_lines(&mut lines, &sample.diag);
	lines.join("\n")
}

fn format_diagnostic_group(group: &DiagGroup) -> (String, usize) {
	if group.samples.len() == 1 {
		return (
			format_single_sample(&group.samples[0], group.code.as_deref(), group.is_error),
			0,
		);
	}

	let total = group.samples.len();
	let icon = if group.is_error {
		"✗ error"
	} else {
		"⚠ warning"
	};
	let code_str = group
		.code
		.as_deref()
		.map(|c| format!("[{c}]"))
		.unwrap_or_default();
	let first_msg = &group.samples[0].diag.message;
	let uniform_message = group.samples.iter().all(|s| &s.diag.message == first_msg);
	let file_label = if group.display_file.is_empty() {
		"<workspace>"
	} else {
		group.display_file.as_str()
	};

	let header = if uniform_message {
		format!("{icon}{code_str}: {first_msg} ({total} occurrences in {file_label})")
	} else {
		format!("{icon}{code_str} in {file_label} ({total} occurrences):")
	};
	let mut lines = vec![header];

	let shown = total.min(MAX_SAMPLES_PER_DIAG_GROUP);
	for sample in &group.samples[..shown] {
		if !uniform_message {
			lines.push(format!("  • {}", sample.diag.message));
		}
		if !sample.display_file.is_empty() {
			lines.push(format!(
				"  --> {}:{}:{}",
				sample.display_file, sample.line_start, sample.col_start
			));
			if let Some(anchored) = &sample.anchored_line {
				lines.push(format!("  {anchored}"));
			}
			if let Some(lbl) = &sample.label {
				lines.push(format!("      label: {lbl}"));
			}
		}
		append_help_lines(&mut lines, &sample.diag);
	}

	let omitted = total.saturating_sub(shown);
	if omitted > 0 {
		let extra_lines: Vec<String> = group.samples[shown..]
			.iter()
			.filter(|s| s.line_start > 0)
			.take(6)
			.map(|s| s.line_start.to_string())
			.collect();
		if extra_lines.is_empty() {
			lines.push(format!("  ... (+{omitted} more in {file_label})"));
		} else {
			lines.push(format!(
				"  ... (+{omitted} more in {file_label} at lines {})",
				extra_lines.join(", ")
			));
		}
	}

	(lines.join("\n"), omitted)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TestRunSummary {
	pub passed: usize,
	pub failed: usize,
	pub ignored: usize,
	pub suites: usize,
}

pub fn parse_test_summary(stdout: &str) -> TestRunSummary {
	let mut summary = TestRunSummary::default();
	for line in stdout.lines() {
		let trimmed = line.trim();
		let Some(rest) = trimmed.strip_prefix("test result: ") else {
			continue;
		};
		let Some((_, metrics)) = rest.split_once('.') else {
			continue;
		};
		summary.suites += 1;
		for part in metrics.split(';') {
			let tokens: Vec<&str> = part.split_whitespace().collect();
			if tokens.len() >= 2
				&& let Ok(n) = tokens[0].parse::<usize>()
			{
				match tokens[1] {
					"passed" => summary.passed += n,
					"failed" => summary.failed += n,
					"ignored" => summary.ignored += n,
					_ => {}
				}
			}
		}
	}
	summary
}

/// Extract compact failed test names from `cargo test` human output, capped at `MAX_FAILED_TEST_NAMES`.
/// Returns `(shown_names, omitted_count)`.
pub fn extract_failed_test_names(stdout: &str) -> (Vec<String>, usize) {
	let mut names = Vec::new();
	let mut seen = HashSet::new();
	fn push_unique(names: &mut Vec<String>, seen: &mut HashSet<String>, raw: &str) {
		let cleaned = raw.trim();
		if !cleaned.is_empty() && cleaned != "main" && seen.insert(cleaned.to_string()) {
			names.push(cleaned.to_string());
		}
	}

	let mut in_failures_list = false;
	for line in stdout.lines() {
		let trimmed = line.trim();
		if trimmed.starts_with('{') {
			continue;
		}
		if trimmed == "failures:" {
			in_failures_list = true;
			continue;
		}
		if in_failures_list {
			if trimmed.is_empty() || trimmed.starts_with("test result:") {
				in_failures_list = false;
			} else if let Some(inner) = trimmed
				.strip_prefix("---- ")
				.and_then(|s| s.strip_suffix(" stdout ----"))
			{
				push_unique(&mut names, &mut seen, inner);
				in_failures_list = false;
			} else if line.starts_with("    ") || line.starts_with('\t') {
				push_unique(&mut names, &mut seen, trimmed);
				continue;
			} else {
				in_failures_list = false;
			}
		}

		if let Some(rest) = trimmed.strip_prefix("test ")
			&& let Some(test_name) = rest.strip_suffix(" ... FAILED")
		{
			push_unique(&mut names, &mut seen, test_name);
		}
	}

	if names.is_empty() {
		for line in stdout.lines() {
			let trimmed = line.trim();
			if let Some(after_thread) = trimmed.strip_prefix("thread '")
				&& let Some((thread_name, _)) = after_thread.split_once("' panicked at ")
			{
				push_unique(&mut names, &mut seen, thread_name);
			}
		}
	}
	let total = names.len();
	let shown = total.min(MAX_FAILED_TEST_NAMES);
	let omitted = total.saturating_sub(shown);
	names.truncate(shown);
	(names, omitted)
}

/// Extract workspace `LINE#HASH|code` anchors for `panicked at file:line:col` lines,
/// capped at `MAX_PANIC_ANCHORS` and returning `(shown_anchors, omitted_count)`.
pub fn extract_panic_anchors_summary(output: &str) -> (Vec<String>, usize) {
	let mut anchors = Vec::new();
	let mut seen = HashSet::new();
	let mut total_unique = 0usize;

	for line in output.lines() {
		let Some((_, after)) = line.split_once("panicked at ") else {
			continue;
		};
		let loc = after.trim().trim_end_matches(':');
		let mut rparts = loc.rsplitn(3, ':');
		let _col_opt = rparts.next();
		let Some(line_str) = rparts.next() else {
			continue;
		};
		let Some(file_part) = rparts.next() else {
			continue;
		};
		let Ok(line_no) = line_str.trim().parse::<usize>() else {
			continue;
		};

		if let Some((rel, anchored)) = read_workspace_anchored_line(file_part, line_no)
			&& seen.insert((rel.clone(), line_no))
		{
			total_unique += 1;
			if anchors.len() < MAX_PANIC_ANCHORS {
				anchors.push(format!("  --> {rel}:{line_no}\n  {anchored}"));
			}
		}
	}

	let omitted = total_unique.saturating_sub(anchors.len());
	(anchors, omitted)
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	#[test]
	fn deduplicates_cargo_json_diagnostics_and_attaches_workspace_line_anchors() {
		let msg = json!({
			"reason": "compiler-message",
			"message": {
				"level": "error",
				"message": "mismatched types",
				"code": { "code": "E0308" },
				"spans": [{
					"file_name": "src/lib.rs",
					"line_start": 10,
					"column_start": 5,
					"is_primary": true,
					"label": "expected `u32`, found `&str`"
				}],
				"children": [{
					"level": "help",
					"message": "try parsing into a number",
					"spans": []
				}]
			}
		})
		.to_string();

		let summary_noise = json!({
			"reason": "compiler-message",
			"message": {
				"level": "error",
				"message": "aborting due to 1 previous error",
				"code": null,
				"spans": [],
				"children": []
			}
		})
		.to_string();

		let stream = format!("{msg}\n{msg}\n{summary_noise}\n");
		let parsed = parse_cargo_json_diagnostics(&stream);

		assert_eq!(parsed.errors, 1);
		assert_eq!(parsed.warnings, 0);
		assert_eq!(parsed.entries.len(), 1);
		assert!(parsed.entries[0].contains("✗ error[E0308]: mismatched types"));
		assert!(parsed.entries[0].contains("--> src/lib.rs:10:5"));
		assert!(parsed.entries[0].contains("10#"));
		assert!(parsed.entries[0].contains("help: try parsing into a number"));
	}

	#[test]
	fn groups_repeated_diagnostics_by_severity_code_and_file_preserving_line_hash_anchors_and_prioritizing_errors()
	 {
		let mut frames = Vec::new();
		// Emit 5 warnings in src/lib.rs on lines 1..=5 first
		for line in 1..=5 {
			frames.push(
				json!({
					"reason": "compiler-message",
					"message": {
						"level": "warning",
						"message": "unused variable: `x`",
						"code": { "code": "unused_variables" },
						"spans": [{
							"file_name": "src/lib.rs",
							"line_start": line,
							"column_start": 1,
							"is_primary": true
						}],
						"children": []
					}
				})
				.to_string(),
			);
		}
		// Then emit 1 error in src/main.rs on line 1
		frames.push(
			json!({
				"reason": "compiler-message",
				"message": {
					"level": "error",
					"message": "cannot find value `missing`",
					"code": { "code": "E0425" },
					"spans": [{
						"file_name": "src/main.rs",
						"line_start": 1,
						"column_start": 1,
						"is_primary": true
					}],
					"children": []
				}
			})
			.to_string(),
		);

		let stream = frames.join("\n");
		let parsed = parse_cargo_json_diagnostics(&stream);

		assert_eq!(parsed.errors, 1);
		assert_eq!(parsed.warnings, 5);
		// 5 repeated warnings in src/lib.rs collapse into 1 grouped entry + 1 error entry = 2 groups!
		assert_eq!(parsed.entries.len(), 2);
		assert_eq!(parsed.omitted_samples, 2); // 5 - MAX_SAMPLES_PER_DIAG_GROUP (3)

		// Error group is ordered ahead of warning group!
		assert!(parsed.entries[0].contains("✗ error[E0425]"));
		assert!(parsed.entries[0].contains("1#"));

		// Grouped warning entry keeps header count, 3 live LINE#HASH anchors, and omitted lines summary.
		let warn_group = &parsed.entries[1];
		assert!(warn_group.contains(
			"⚠ warning[unused_variables]: unused variable: `x` (5 occurrences in src/lib.rs)"
		));
		assert!(warn_group.contains("1#"));
		assert!(warn_group.contains("2#"));
		assert!(warn_group.contains("3#"));
		assert!(!warn_group.contains("--> src/lib.rs:4:1"));
		assert!(warn_group.contains("(+2 more in src/lib.rs at lines 4, 5)"));
	}

	#[test]
	fn parses_multi_suite_cargo_test_totals_failed_names_and_capped_panic_anchors() {
		let mut stdout = String::from(
			"\
running 12 tests
test alpha::ok_one ... ok
test alpha::broken_first ... FAILED
test beta::broken_second ... FAILED
test result: ok. 12 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s

running 3 tests
test result: FAILED. 2 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
",
		);
		for line_no in 1..=11 {
			stdout.push_str(&format!(
				"thread 'case_{line_no}' panicked at src/lib.rs:{line_no}:5:\nassertion failed\n"
			));
		}

		let summary = parse_test_summary(&stdout);
		assert_eq!(summary.suites, 2);
		assert_eq!(summary.passed, 14);
		assert_eq!(summary.failed, 2);
		assert_eq!(summary.ignored, 1);

		let (failed_names, omitted_names) = extract_failed_test_names(&stdout);
		assert_eq!(
			failed_names,
			vec![
				"alpha::broken_first".to_string(),
				"beta::broken_second".to_string()
			]
		);
		assert_eq!(omitted_names, 0);

		let (anchors, omitted_panics) = extract_panic_anchors_summary(&stdout);
		assert_eq!(anchors.len(), MAX_PANIC_ANCHORS);
		assert_eq!(omitted_panics, 3); // lines 1..=11 in src/lib.rs -> 11 unique > 8
		assert!(anchors[0].contains("--> src/lib.rs:1"));
		assert!(anchors[0].contains("1#"));
	}
}
