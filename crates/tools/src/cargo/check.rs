//! `cargo check`/`clippy` runners, test-compile classification, and test output rendering.

use rig::tool::ToolExecutionError;

use crate::workspace::{active_cargo_lock, active_verify_tracker};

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
	deny_warnings: bool,
) -> Result<(bool, ParsedCheckReport, String, String), ToolExecutionError> {
	let tracker = active_verify_tracker();
	let start_gen = tracker.current_generation();
	let subcmd = if clippy { "clippy" } else { "check" };
	let mut args = vec![
		subcmd,
		"--workspace",
		"--message-format=json",
		"--color=never",
	];
	if include_tests {
		args.push("--all-targets");
	}
	if deny_warnings {
		args.extend(["--", "-D", "warnings"]);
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
	deny_warnings: bool,
) -> Result<(bool, ParsedCheckReport, String, String), ToolExecutionError> {
	let _lock = active_cargo_lock().lock_owned().await;
	run_check_unlocked(include_tests, clippy, deny_warnings).await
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
mod tests;
