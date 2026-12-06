//! `cargo check`/`clippy` runners, test-compile classification, and test output rendering.

use rig::tool::ToolExecutionError;

use crate::loop_v1::tools::workspace::{active_cargo_lock, active_verify_tracker};

use super::diagnostics::{
	MAX_TEST_OUTPUT_CHARS, ParsedCheckReport, TestRunSummary, append_overflow_pointer,
	extract_failed_test_names, extract_panic_anchors_summary, failed_verify_badge,
	parse_cargo_json_diagnostics, persist_overflow_output, targeted_verify_badge,
	truncate_middle_tracked, verify_badge,
};
use super::run::{combine_raw_streams, env_timeout, run_cargo_command};

#[cfg(test)]
use super::diagnostics::format_check_output;
#[cfg(test)]
use super::diagnostics::parse_test_summary;

const DEFAULT_CHECK_TIMEOUT_SECS: u64 = 180;

pub(super) async fn run_check_unlocked(
	include_tests: bool,
	clippy: bool,
) -> Result<(bool, ParsedCheckReport, String, String), ToolExecutionError> {
	let tracker = active_verify_tracker();
	let start_gen = tracker.current_generation();
	let subcmd = if clippy { "clippy" } else { "check" };
	let mut args = vec![subcmd, "--message-format=json", "--color=never"];
	if include_tests {
		args.push("--all-targets");
	}

	let label = if clippy {
		"cargo clippy"
	} else {
		"cargo check"
	};
	let timeout = env_timeout("LOOP_CARGO_CHECK_TIMEOUT_SECS", DEFAULT_CHECK_TIMEOUT_SECS);
	let out = run_cargo_command(&args, timeout, label).await?;

	let ok = out.status.success();
	tracker.record_check_for_gen(ok, start_gen);

	let stdout = String::from_utf8_lossy(&out.stdout);
	let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
	let report = parse_cargo_json_diagnostics(&stdout);
	let raw = combine_raw_streams(&stdout, &stderr);
	Ok((ok, report, stderr, raw))
}

pub(super) async fn run_check_internal(
	include_tests: bool,
	clippy: bool,
) -> Result<(bool, ParsedCheckReport, String, String), ToolExecutionError> {
	let _lock = active_cargo_lock().lock_owned().await;
	run_check_unlocked(include_tests, clippy).await
}

/// A `cargo test` run failed to compile when no suite ran and rustc emitted diagnostics.
pub(super) fn is_test_compile_failure(
	ok: bool,
	summary: &TestRunSummary,
	report: &ParsedCheckReport,
) -> bool {
	!ok && summary.suites == 0 && (report.errors > 0 || !report.entries.is_empty())
}

/// Render the human-readable part of a `cargo test` stream with compact failed test names,
/// bounded `LINE#HASH` panic anchors, middle-truncated streams, and optional overflow log pointers.
pub(super) fn render_test_output_detailed(
	ok: bool,
	filtered: bool,
	nocapture: bool,
	summary: &TestRunSummary,
	stdout: &str,
	stderr: &str,
	persist_overflow: bool,
) -> String {
	let badge = if !ok {
		failed_verify_badge()
	} else if filtered {
		targeted_verify_badge()
	} else {
		verify_badge()
	};
	let mut rendered = format!(
		"cargo test: {} ({} passed, {} failed, {} ignored) {badge}",
		if ok { "ok" } else { "failed" },
		summary.passed,
		summary.failed,
		summary.ignored,
	);

	let mut truncated = false;
	if !ok || nocapture {
		let human_stdout: String = stdout
			.lines()
			.filter(|l| !l.trim_start().starts_with('{'))
			.collect::<Vec<_>>()
			.join("\n");

		if !ok {
			let (failed_names, omitted_names) = extract_failed_test_names(&human_stdout);
			if !failed_names.is_empty() {
				rendered.push_str("\nfailed tests: ");
				rendered.push_str(&failed_names.join(", "));
				if omitted_names > 0 {
					rendered.push_str(&format!(" ... (+{omitted_names} more)"));
					truncated = true;
				}
			}
		}

		let (panic_anchors, omitted_panics) = extract_panic_anchors_summary(&human_stdout);
		if !panic_anchors.is_empty() {
			rendered.push_str("\n--- panic anchors ---\n");
			rendered.push_str(&panic_anchors.join("\n"));
			if omitted_panics > 0 {
				rendered.push_str(&format!(
					"\n  ... (+{omitted_panics} more panic anchors omitted)"
				));
				truncated = true;
			}
		}

		let stdout_trimmed = human_stdout.trim();
		if !stdout_trimmed.is_empty() {
			rendered.push_str("\n--- stdout ---\n");
			let (trunc_out, was_trunc) =
				truncate_middle_tracked(stdout_trimmed, MAX_TEST_OUTPUT_CHARS);
			rendered.push_str(&trunc_out);
			truncated |= was_trunc;
		}
		if !ok {
			let stderr_trimmed = stderr.trim();
			if !stderr_trimmed.is_empty() {
				rendered.push_str("\n--- stderr ---\n");
				let (trunc_err, was_trunc) =
					truncate_middle_tracked(stderr_trimmed, MAX_TEST_OUTPUT_CHARS);
				rendered.push_str(&trunc_err);
				truncated |= was_trunc;
			}
		}

		if truncated && persist_overflow {
			let full_raw = combine_raw_streams(&human_stdout, stderr);
			let saved = persist_overflow_output("test", &full_raw);
			append_overflow_pointer(&mut rendered, saved.as_deref());
		}
	}

	rendered
}

#[cfg(test)]
fn render_test_output(
	ok: bool,
	nocapture: bool,
	summary: &TestRunSummary,
	stdout: &str,
	stderr: &str,
) -> String {
	render_test_output_detailed(ok, false, nocapture, summary, stdout, stderr, false)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn test_compile_failure_requires_failed_run_without_suites_and_with_diagnostics() {
		let mut report = ParsedCheckReport::default();
		let summary = TestRunSummary::default();
		assert!(!is_test_compile_failure(true, &summary, &report));
		assert!(!is_test_compile_failure(false, &summary, &report));

		report.errors = 1;
		report.entries.push("✗ error: mismatched types".to_string());
		assert!(is_test_compile_failure(false, &summary, &report));

		let suites_ran = TestRunSummary {
			suites: 1,
			passed: 3,
			..Default::default()
		};
		assert!(!is_test_compile_failure(false, &suites_ran, &report));

		let warnings_only = ParsedCheckReport {
			warnings: 2,
			..Default::default()
		};
		assert!(!is_test_compile_failure(false, &summary, &warnings_only));
	}

	#[test]
	fn fused_stream_yields_both_json_warnings_and_test_summary() {
		let warning = serde_json::json!({
			"reason": "compiler-message",
			"message": {
				"level": "warning",
				"message": "unused variable: `x`",
				"code": { "code": "unused_variables" },
				"spans": [{
					"file_name": "src/lib.rs",
					"line_start": 1,
					"column_start": 1,
					"is_primary": true
				}],
				"children": []
			}
		})
		.to_string();
		let stdout = format!(
			"{warning}\nrunning 1 test\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
		);

		let report = parse_cargo_json_diagnostics(&stdout);
		let summary = parse_test_summary(&stdout);
		assert_eq!(report.errors, 0);
		assert_eq!(report.warnings, 1);
		assert_eq!(report.entries.len(), 1);
		assert_eq!(summary.suites, 1);
		assert_eq!(summary.passed, 1);
		assert!(!is_test_compile_failure(false, &summary, &report));
		let check_output = format_check_output("cargo check", true, &report, "");
		assert!(check_output.starts_with("cargo check: ok (0 errors, 1 warning)"));
		assert!(check_output.contains(report.entries[0].as_str()));
	}

	#[test]
	fn fused_compile_error_stream_is_classified_as_a_check_failure() {
		let error = serde_json::json!({
			"reason": "compiler-message",
			"message": {
				"level": "error",
				"message": "mismatched types",
				"code": { "code": "E0308" },
				"spans": [{
					"file_name": "src/lib.rs",
					"line_start": 1,
					"column_start": 1,
					"is_primary": true
				}],
				"children": []
			}
		})
		.to_string();
		let stdout = format!("{error}\nerror: could not compile `demo`\n");

		let report = parse_cargo_json_diagnostics(&stdout);
		let summary = parse_test_summary(&stdout);
		assert_eq!(report.errors, 1);
		assert_eq!(summary.suites, 0);
		assert!(is_test_compile_failure(false, &summary, &report));

		let rendered = format_check_output("cargo check", false, &report, "cargo failed");
		assert!(rendered.starts_with("cargo check: failed"));
		assert!(rendered.contains("mismatched types"));
		assert!(!rendered.contains("[workspace verified ✓]"));
	}

	#[test]
	fn shared_test_renderer_includes_failed_names_panic_anchors_stdout_and_stderr_on_failure()
	{
		let stdout = "\
running 1 test
thread 'demo' panicked at src/lib.rs:1:1:
assertion failed
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s";
		let stderr = "test binary exited with code 101";
		let summary = parse_test_summary(stdout);

		let rendered = render_test_output(false, false, &summary, stdout, stderr);
		assert!(rendered.contains("cargo test: failed (0 passed, 1 failed, 0 ignored)"));
		assert!(rendered.contains("failed tests: demo"));
		assert!(rendered.contains("--- panic anchors ---"));
		assert!(rendered.contains("src/lib.rs:1"));
		assert!(rendered.contains("1#"));
		assert!(rendered.contains("--- stdout ---"));
		assert!(rendered.contains("assertion failed"));
		assert!(rendered.contains("--- stderr ---"));
		assert!(rendered.contains(stderr));
		assert!(!rendered.contains("[workspace verified ✓]"));

		let ok_rendered = render_test_output(true, false, &summary, stdout, stderr);
		assert!(!ok_rendered.contains("--- stdout ---"));
		assert!(!ok_rendered.contains("--- stderr ---"));
	}
}
