//! Strongly-typed Cargo verification framework (`cargo_verify`, `cargo_check`, `cargo_test`, `cargo_fmt`)
//! with per-target async build locking, revision-bound verification manifests, concurrent
//! per-key coalescing, wall-clock timeouts, and process-group cleanup on cancellation.
//!
//! Submodules:
//! - [`run`]: Cargo process execution with wall-clock timeouts and process-group cleanup.
//! - [`check`]: `cargo check`/`clippy` runners, test-compile classification, and test rendering.
//! - [`test`]: `cargo test` runners and the fused verify check+test stream.
//! - [`fmt`]: Scoped Rust file collection and `cargo fmt` runners.
//! - [`verify`]: The scheduled/coalesced/cached full verification pipeline and `cargo_verify`.
//! - [`diagnostics`]: `rustc` NDJSON diagnostic parser, `(severity, code, file)` grouping, `LINE#HASH` anchors, and test/overflow parsers.
//! - [`manifest`]: Revision/dirty content fingerprinting, bounded memory + persistent verification cache, and async coalescing gates.

mod check;
mod diagnostics;
mod fmt;
mod manifest;
mod run;
mod test;
mod verify;

pub(super) use fmt::run_fmt_internal;
pub use verify::{CargoVerify, cargo_verify};

use crate::loop_v1::tools::workspace::active_cargo_lock;
use check::{run_check_internal, run_check_unlocked};
use diagnostics::format_check_output_with_overflow;
use fmt::run_fmt_unlocked;
use test::run_test_internal;

use core::result::Result;

use rig::tool::ToolExecutionError;

/// Inline check helper invoked by `refactor_rename` when `verify: "check"`.
pub(super) async fn run_inline_check() -> Result<String, ToolExecutionError> {
	let (ok, report, stderr, raw) = run_check_internal(true, false).await?;
	Ok(format_check_output_with_overflow(
		"cargo check",
		ok,
		&report,
		&stderr,
		Some(&raw),
	))
}

/// Pre-flight compilation check helper (caller must hold `active_cargo_lock()`) returning `(passed, formatted_diagnostics)`.
pub(crate) async fn run_preflight_check_locked() -> Result<(bool, String), ToolExecutionError>
{
	let (ok, report, stderr, raw) = run_check_unlocked(true, false).await?;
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
		run_check_unlocked(include_tests.unwrap_or(true), use_clippy).await?;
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
mod tests {
	use crate::loop_v1::paths::CanonicalizeExt;
	use crate::loop_v1::tools::workspace::cargo_lock_for_target_dir;
	use std::sync::atomic::{AtomicUsize, Ordering};

	static CARGO_TEST_SEQ: AtomicUsize = AtomicUsize::new(1);

	pub(crate) fn create_temp_workspace(prefix: &str) -> std::path::PathBuf {
		let seq = CARGO_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
		let dir = std::env::temp_dir().join(format!(
			"loop_cargo_verify_{prefix}_{}_{seq}",
			std::process::id()
		));
		std::fs::create_dir_all(dir.join("src")).unwrap();
		std::fs::create_dir_all(dir.join("crates/base")).unwrap();
		std::fs::write(dir.join("crates/base/build.rs"), "fn main() {}\n").unwrap();
		std::fs::write(
			dir.join("Cargo.toml"),
			"[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
		)
		.unwrap();
		std::fs::write(
			dir.join("src/lib.rs"),
			"pub fn answer() -> i32 {\n\t42\n}\n",
		)
		.unwrap();
		dir.canonicalize_plain().unwrap()
	}

	#[tokio::test]
	async fn independent_target_locks_allow_parallel_progress_while_same_target_serializes() {
		let base = create_temp_workspace("target_locks");
		let target_1 = base.join("t1");
		let target_2 = base.join("t2");

		let lock_1a = cargo_lock_for_target_dir(&target_1);
		let lock_1b = cargo_lock_for_target_dir(&target_1);
		let lock_2 = cargo_lock_for_target_dir(&target_2);

		let guard_1 = lock_1a.lock_owned().await;
		assert!(
			lock_1b.try_lock().is_err(),
			"same target dir lock must serialize concurrent callers"
		);
		let guard_2 = lock_2
			.try_lock_owned()
			.expect("distinct target dir lock must not contend with target_1");
		drop(guard_2);
		drop(guard_1);
		assert!(lock_1b.try_lock().is_ok());

		let _ = std::fs::remove_dir_all(&base);
	}
}
