//! `cargo test` runners: the standalone runner and the fused verify check+test stream.

use rig::tool::ToolExecutionError;

use crate::workspace::{active_cargo_lock, active_verify_tracker};

use super::check::{is_test_compile_failure, render_test_output_detailed};
use super::diagnostics::{
	ParsedCheckReport, TestRunSummary, format_check_output_with_overflow,
	parse_cargo_json_diagnostics, parse_test_summary,
};
use super::run::{combine_raw_streams, env_timeout, run_cargo_command};

const DEFAULT_TEST_TIMEOUT_SECS: u64 = 300;

/// Judges a `cargo test` filter at the one place it reaches a cargo command line.
///
/// The filter is the only model-chosen text that cargo parses as an argument of its own: a value
/// like `--config=target.'cfg(all())'.runner="<command>"` is taken as an option and rewrites what
/// runs the tests. A filter may only name tests — the name of a test, or part of one, as
/// `cargo test` takes it after `--` — so anything else is refused before cargo is started. A
/// leading or trailing `::` is a name fragment cargo accepts, so it passes unchanged.
pub(super) fn checked_test_filter(filter: &str) -> Result<&str, ToolExecutionError> {
	let trimmed = filter.trim();
	let refuse = |why: &str| {
		ToolExecutionError::permission_denied(format!(
			"refused test filter '{trimmed}': {why}. A filter is the name of a test, or part of \
			 one, as `cargo test` takes it after `--`; it cannot carry cargo options"
		))
	};
	if trimmed.starts_with('-') {
		return Err(refuse(
			"it begins with `-`, which cargo would take as one of its own options",
		));
	}
	if trimmed.chars().any(char::is_whitespace) {
		return Err(refuse("it carries whitespace"));
	}
	if trimmed
		.chars()
		.any(|ch| ch.is_control() || matches!(ch, '=' | '"' | '\''))
	{
		return Err(refuse(
			"it carries a character a test's name never has (`=`, a quote, or a control character)",
		));
	}
	Ok(trimmed)
}

/// The acceptance decision about a filtered test run, taken where its result is read.
///
/// `cargo test <filter>` exits 0 when the filter matches nothing — every binary reports
/// `running 0 tests` — so a green exit proves nothing on its own: a renamed test, a typo, or
/// a moved test would read as a pass. Where the result decides an acceptance (the Refinery's
/// held-out check, and `cargo_verify` with a filter), a green exit that executed no test is
/// failed with the reason instead. A run with no filter is not judged here: the full suite
/// proves itself.
pub(super) fn judge_filtered_test_run(
	filter: &str,
	ok: bool,
	summary: &TestRunSummary,
) -> Result<(), ToolExecutionError> {
	if ok && summary.ran == 0 {
		return Err(ToolExecutionError::other(format!(
			"cargo test: the filter '{filter}' matched no test: {} suite(s) reported, 0 tests \
			 executed. A run that executes no test is not a pass; the filter names no test any \
			 more (renamed, moved, or a typo), so fix the filter or drop it.",
			summary.suites
		)));
	}
	Ok(())
}

pub(super) async fn run_test_unlocked(
	filter: Option<&str>,
	nocapture: bool,
) -> Result<(bool, TestRunSummary, String, String), ToolExecutionError> {
	let tracker = active_verify_tracker();
	let start_gen = tracker.current_generation();
	let mut args = vec![
		"test",
		"--workspace",
		"--message-format=json",
		"--color=never",
	];
	let trimmed_filter = filter.map(str::trim).filter(|s| !s.is_empty());
	if let Some(f) = trimmed_filter {
		// Judged before the command is assembled: cargo is never started with a filter that
		// is not a test's name.
		args.push(checked_test_filter(f)?);
	}
	if nocapture {
		args.extend(["--", "--nocapture"]);
	}

	let timeout = env_timeout("LOOP_CARGO_TEST_TIMEOUT_SECS", DEFAULT_TEST_TIMEOUT_SECS);
	let out = run_cargo_command(&args, timeout, "cargo test").await?;

	let ok = out.status.success();
	tracker.record_test_for_gen(ok, trimmed_filter.is_some(), start_gen);

	let stdout = String::from_utf8_lossy(&out.stdout);
	let stderr = String::from_utf8_lossy(&out.stderr);
	let summary = parse_test_summary(&stdout);
	let raw = combine_raw_streams(&stdout, &stderr);

	if !ok && summary.suites == 0 {
		let compile_report = parse_cargo_json_diagnostics(&stdout);
		if is_test_compile_failure(ok, &summary, &compile_report) {
			return Ok((
				false,
				summary,
				format_check_output_with_overflow(
					"cargo test (compile)",
					false,
					&compile_report,
					stderr.trim(),
					Some(&raw),
				),
				raw,
			));
		}
	}

	Ok((
		ok,
		summary,
		render_test_output_detailed(
			ok,
			trimmed_filter.is_some(),
			nocapture,
			&summary,
			&stdout,
			&stderr,
			true,
		),
		raw,
	))
}

pub(super) async fn run_test_internal(
	filter: Option<&str>,
	nocapture: bool,
) -> Result<(bool, TestRunSummary, String), ToolExecutionError> {
	let _lock = active_cargo_lock().lock_owned().await;
	let (ok, summary, rendered, _) = run_test_unlocked(filter, nocapture).await?;
	Ok((ok, summary, rendered))
}

/// Single-pass verification test: `cargo test` compiles the library and test targets, so a
/// separate `cargo check --all-targets` would compile them twice. Both the check report and
/// the test summary are derived from this one JSON stream.
pub(super) async fn run_fused_verify_test_unlocked()
-> Result<(bool, ParsedCheckReport, TestRunSummary, String, String), ToolExecutionError> {
	let tracker = active_verify_tracker();
	let start_gen = tracker.current_generation();
	let args = [
		"test",
		"--workspace",
		"--message-format=json",
		"--color=never",
	];
	let timeout = env_timeout("LOOP_CARGO_TEST_TIMEOUT_SECS", DEFAULT_TEST_TIMEOUT_SECS);
	let out = run_cargo_command(&args, timeout, "cargo test").await?;

	let ok = out.status.success();
	let stdout = String::from_utf8_lossy(&out.stdout);
	let stderr = String::from_utf8_lossy(&out.stderr);
	let report = parse_cargo_json_diagnostics(&stdout);
	let summary = parse_test_summary(&stdout);
	let raw = combine_raw_streams(&stdout, &stderr);

	if is_test_compile_failure(ok, &summary, &report) {
		tracker.record_check_for_gen(false, start_gen);
		let formatted = format_check_output_with_overflow(
			"cargo check",
			false,
			&report,
			stderr.trim(),
			Some(&raw),
		);
		return Ok((false, report, summary, formatted, raw));
	}

	// A suite summary proves compilation succeeded even when tests failed.
	tracker.record_check_for_gen(ok || summary.suites > 0, start_gen);
	tracker.record_test_for_gen(ok, false, start_gen);

	let rendered =
		render_test_output_detailed(ok, false, false, &summary, &stdout, &stderr, true);
	Ok((ok, report, summary, rendered, raw))
}
