//! Strongly-typed Cargo verification framework (`cargo_verify`, `cargo_check`, `cargo_test`, `cargo_fmt`)
//! with per-target async build locking, revision-bound verification manifests, concurrent
//! per-key coalescing, wall-clock timeouts, and process-group cleanup on cancellation.
//!
//! Submodules:
//! - run: Cargo process execution with wall-clock timeouts and process-group cleanup.
//! - check: `cargo check`/`clippy` runners, test-compile classification, and test rendering.
//! - test: `cargo test` runners and the fused verify check+test stream.
//! - fmt: Scoped Rust file collection and `cargo fmt` runners.
//! - verify: The scheduled/coalesced/cached full verification pipeline and `cargo_verify`.
//! - diagnostics: `rustc` NDJSON diagnostic parser, `(severity, code, file)` grouping, `LINE#HASH` anchors, and test/overflow parsers.
//! - manifest: Revision/dirty content fingerprinting, bounded memory + persistent verification cache, and async coalescing gates.

mod check;
mod diagnostics;
mod fmt;
mod manifest;
mod run;
mod test;
mod verify;

pub use diagnostics::verify_output_is_green;
pub(super) use fmt::run_fmt_internal;
pub use verify::{CargoVerify, cargo_verify};

use crate::workspace::active_cargo_lock;
use check::{run_check_internal, run_check_unlocked};
use diagnostics::format_check_output_with_overflow;
use fmt::run_fmt_unlocked;
use test::run_test_internal;

use core::result::Result;

use rig::tool::ToolExecutionError;

/// Inline check helper invoked by `refactor_rename` when `verify: "check"`.
pub(super) async fn run_inline_check() -> Result<String, ToolExecutionError> {
	let (ok, report, stderr, raw) = run_check_internal(true, false, false).await?;
	Ok(format_check_output_with_overflow(
		"cargo check",
		ok,
		&report,
		&stderr,
		Some(&raw),
	))
}

/// Pre-flight compilation check helper (caller must hold `active_cargo_lock()`) returning `(passed, formatted_diagnostics)`.
pub async fn run_preflight_check_locked() -> Result<(bool, String), ToolExecutionError> {
	let (ok, report, stderr, raw) = run_check_unlocked(true, false, false).await?;
	Ok((
		ok,
		format_check_output_with_overflow("cargo check", ok, &report, &stderr, Some(&raw)),
	))
}

/// Run `cargo fmt` in the workspace root.
#[rig::rig_tool(description = "Run cargo fmt to format Rust source files.")]
pub async fn cargo_fmt() -> Result<String, ToolExecutionError> {
	match run_fmt_internal().await? {
		None => Ok("cargo fmt: passed".to_string()),
		Some(err) => Ok(format!("cargo fmt: failed\n{err}")),
	}
}

/// Run `cargo check` (or `clippy`), optionally formatting first (`fmt: true`), with `LINE#HASH` diagnostics.
#[rig::rig_tool(
	description = "Run cargo check (or clippy) with deduplicated 'LINE#HASH|code' diagnostics.",
	params(
		include_tests = "Check --all-targets (default: true)",
		clippy = "Run clippy instead of check (default: false)",
		fmt = "Run cargo fmt before checking (default: false)"
	)
)]
pub async fn cargo_check(
	include_tests: Option<bool>,
	clippy: Option<bool>,
	fmt: Option<bool>,
) -> Result<String, ToolExecutionError> {
	let _lock = active_cargo_lock().lock_owned().await;
	if fmt.unwrap_or(false)
		&& let Some(err) = run_fmt_unlocked().await?
	{
		return Ok(format!("cargo fmt: failed\n{err}"));
	}
	let use_clippy = clippy.unwrap_or(false);
	let label = if use_clippy {
		"cargo clippy"
	} else {
		"cargo check"
	};
	let (ok, report, stderr, raw) =
		run_check_unlocked(include_tests.unwrap_or(true), use_clippy, false).await?;
	Ok(format_check_output_with_overflow(
		label,
		ok,
		&report,
		&stderr,
		Some(&raw),
	))
}

/// Run `cargo test` with structured pass/fail counts and panic `LINE#HASH` anchors.
#[rig::rig_tool(
	description = "Run cargo test returning pass/fail counts and panic anchors on failure.",
	params(
		filter = "Optional test filter",
		nocapture = "Pass --nocapture (default: false)"
	)
)]
pub async fn cargo_test(
	filter: Option<String>,
	nocapture: Option<bool>,
) -> Result<String, ToolExecutionError> {
	let (_, _, rendered) =
		run_test_internal(filter.as_deref(), nocapture.unwrap_or(false)).await?;
	Ok(rendered)
}

#[cfg(test)]
mod tests;
