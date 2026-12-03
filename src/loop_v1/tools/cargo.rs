//! Strongly-typed Cargo verification framework (`cargo_verify`, `cargo_check`, `cargo_test`, `cargo_fmt`)
//! with per-target async build locking, revision-bound verification manifests, concurrent
//! per-key coalescing, wall-clock timeouts, and process-group cleanup on cancellation.
//!
//! Submodules:
//! - [`diagnostics`]: `rustc` NDJSON diagnostic parser, `(severity, code, file)` grouping, `LINE#HASH` anchors, and test/overflow parsers.
//! - [`manifest`]: Revision/dirty content fingerprinting, bounded memory + persistent verification cache, and async coalescing gates.

mod diagnostics;
mod manifest;

#[cfg(test)]
use diagnostics::format_check_output;
use diagnostics::{
	MAX_TEST_OUTPUT_CHARS, ParsedCheckReport, TestRunSummary,
	append_bounded_diagnostics_tracked, append_overflow_pointer, extract_failed_test_names,
	extract_panic_anchors_summary, failed_verify_badge, format_check_output_with_overflow,
	parse_cargo_json_diagnostics, parse_test_summary, persist_overflow_output,
	targeted_verify_badge, truncate_middle_tracked, verify_badge,
};
use manifest::{
	GLOBAL_VERIFY_SCHEDULER, Sha256, VERIFY_CACHE_SCHEMA_VERSION, VerifyCacheKey,
	VerifyCommandParams, VerifyManifest, VerifyScheduler, VerifySuiteKind,
	WorkspaceVerifySnapshot, active_toolchain_identity, capture_workspace_snapshot,
	is_verify_cache_disabled, now_unix_ms,
};

use crate::loop_v1::build_info::{SourceRevision, source_revision_at};
use core::result::Result;
use std::{future::Future, path::Path, process::Stdio, time::Duration};

use rig::tool::ToolExecutionError;
use tokio::{io::AsyncReadExt, process::Command};

use super::process_tree::{ProcessTree, isolate};
use super::workspace::{
	IGNORED_DIRS, VerificationTracker, active_cargo_lock, active_task_scope,
	active_verify_tracker, is_isolated_worktree, is_secret_path, shared_host_target_dir,
	workspace_root,
};

const DEFAULT_FMT_TIMEOUT_SECS: u64 = 60;
const DEFAULT_CHECK_TIMEOUT_SECS: u64 = 180;
const DEFAULT_TEST_TIMEOUT_SECS: u64 = 300;

fn env_timeout(var: &str, default_secs: u64) -> Duration {
	let secs = std::env::var(var)
		.ok()
		.and_then(|v| v.trim().parse::<u64>().ok())
		.filter(|&s| s > 0)
		.unwrap_or(default_secs);
	Duration::from_secs(secs)
}

/// Run one cargo command in the workspace, and take its whole process tree down if it is
/// cancelled (`Ctrl+C`) or times out, so no orphaned `rustc` or looping test binary holds
/// `target/.cargo-lock`.
async fn run_cargo_command(
	args: &[&str],
	timeout: Duration,
	label: &str,
) -> Result<std::process::Output, ToolExecutionError> {
	let active_root = workspace_root();
	let mut cmd = Command::new("cargo");
	cmd.args(args)
		.current_dir(&active_root)
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.kill_on_drop(true);
	if is_isolated_worktree() && std::env::var_os("CARGO_TARGET_DIR").is_none() {
		cmd.env("CARGO_TARGET_DIR", shared_host_target_dir());
	}
	isolate(&mut cmd);

	let mut child = cmd
		.spawn()
		.map_err(|e| ToolExecutionError::other(format!("failed to spawn `{label}`: {e}")))?;
	let (stdout, stderr) = match (child.stdout.take(), child.stderr.take()) {
		(Some(stdout), Some(stderr)) => (stdout, stderr),
		_ => {
			return Err(ToolExecutionError::other(format!(
				"`{label}` pipes missing"
			)));
		}
	};
	// The child stays here, alive, so a timeout can take its whole tree down.
	let mut tree = ProcessTree::new(&child);
	let output = async {
		let (status, stdout, stderr) =
			tokio::join!(child.wait(), read_all(stdout), read_all(stderr));
		Ok::<_, std::io::Error>((status?, stdout?, stderr?))
	};

	match tokio::time::timeout(timeout, output).await {
		Ok(output) => {
			let (status, stdout, stderr) = output
				.map_err(|e| ToolExecutionError::other(format!("`{label}` I/O error: {e}")))?;
			tree.disarm();
			Ok(std::process::Output {
				status,
				stdout,
				stderr,
			})
		}
		Err(_) => Err(ToolExecutionError::other(format!(
			"`{label}` timed out after {}s and was terminated (check for infinite loops or deadlocks)",
			timeout.as_secs()
		))),
	}
}

async fn read_all<R: tokio::io::AsyncRead + Unpin>(mut pipe: R) -> std::io::Result<Vec<u8>> {
	let mut bytes = Vec::new();
	pipe.read_to_end(&mut bytes).await?;
	Ok(bytes)
}

fn combine_raw_streams(stdout: &str, stderr: &str) -> String {
	if stderr.trim().is_empty() {
		stdout.to_string()
	} else if stdout.trim().is_empty() {
		stderr.to_string()
	} else {
		format!("=== stdout ===\n{stdout}\n=== stderr ===\n{stderr}")
	}
}

async fn run_check_unlocked(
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

async fn run_check_internal(
	include_tests: bool,
	clippy: bool,
) -> Result<(bool, ParsedCheckReport, String, String), ToolExecutionError> {
	let _lock = active_cargo_lock().lock_owned().await;
	run_check_unlocked(include_tests, clippy).await
}

/// A `cargo test` run failed to compile when no suite ran and rustc emitted diagnostics.
fn is_test_compile_failure(
	ok: bool,
	summary: &TestRunSummary,
	report: &ParsedCheckReport,
) -> bool {
	!ok && summary.suites == 0 && (report.errors > 0 || !report.entries.is_empty())
}

/// Render the human-readable part of a `cargo test` stream with compact failed test names,
/// bounded `LINE#HASH` panic anchors, middle-truncated streams, and optional overflow log pointers.
fn render_test_output_detailed(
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

async fn run_test_unlocked(
	filter: Option<&str>,
	nocapture: bool,
) -> Result<(bool, TestRunSummary, String, String), ToolExecutionError> {
	let tracker = active_verify_tracker();
	let start_gen = tracker.current_generation();
	let mut args = vec!["test", "--message-format=json", "--color=never"];
	let trimmed_filter = filter.map(str::trim).filter(|s| !s.is_empty());
	if let Some(f) = trimmed_filter {
		args.push(f);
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

async fn run_test_internal(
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
async fn run_fused_verify_test_unlocked()
-> Result<(bool, ParsedCheckReport, TestRunSummary, String, String), ToolExecutionError> {
	let tracker = active_verify_tracker();
	let start_gen = tracker.current_generation();
	let args = ["test", "--message-format=json", "--color=never"];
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

fn collect_scoped_rust_files(
	root: &Path,
	current: &Path,
	scope: &super::workspace::TaskScope,
	out: &mut Vec<String>,
) {
	let Ok(entries) = std::fs::read_dir(current) else {
		return;
	};
	let mut sorted: Vec<_> = entries.flatten().collect();
	sorted.sort_by_key(|e| e.file_name());
	for entry in sorted {
		let Ok(ft) = entry.file_type() else {
			continue;
		};
		if ft.is_symlink() {
			continue;
		}
		let path = entry.path();
		let fname = entry.file_name();
		let fname_str = fname.to_string_lossy();
		let Ok(rel_raw) = path.strip_prefix(root) else {
			continue;
		};
		let rel = rel_raw.to_string_lossy().replace('\\', "/");
		if ft.is_dir() {
			if IGNORED_DIRS.contains(&fname_str.as_ref()) || !scope.overlaps_write_rel(&rel) {
				continue;
			}
			collect_scoped_rust_files(root, &path, scope, out);
		} else if ft.is_file()
			&& path.extension().and_then(|e| e.to_str()) == Some("rs")
			&& !is_secret_path(&path)
			&& scope.allows_write_rel(&rel)
		{
			out.push(rel);
		}
	}
}

fn compute_fmt_scope_signature(active_root: &Path, auto_fmt: bool) -> Option<String> {
	if !auto_fmt {
		return None;
	}
	let scope = active_task_scope()?;
	if !scope.has_explicit_owns() {
		return None;
	}
	let mut rs_files = Vec::new();
	collect_scoped_rust_files(active_root, active_root, &scope, &mut rs_files);
	let mut hasher = Sha256::new();
	hasher.update_field(b"scoped-fmt-v1");
	for file in &rs_files {
		hasher.update_field(file.as_bytes());
	}
	Some(format!("scoped:{}", hasher.finalize_hex()))
}

async fn run_fmt_unlocked() -> Result<Option<String>, ToolExecutionError> {
	let timeout = env_timeout("LOOP_CARGO_FMT_TIMEOUT_SECS", DEFAULT_FMT_TIMEOUT_SECS);
	let out = if let Some(scope) = active_task_scope()
		&& scope.has_explicit_owns()
	{
		let active_root = workspace_root();
		let mut rs_files = Vec::new();
		collect_scoped_rust_files(&active_root, &active_root, &scope, &mut rs_files);
		if rs_files.is_empty() {
			return Ok(None);
		}
		let mut args: Vec<&str> = Vec::with_capacity(rs_files.len() + 2);
		args.push("fmt");
		args.push("--");
		for file in &rs_files {
			args.push(file.as_str());
		}
		run_cargo_command(&args, timeout, "cargo fmt").await?
	} else {
		run_cargo_command(&["fmt"], timeout, "cargo fmt").await?
	};

	if out.status.success() {
		Ok(None)
	} else {
		Ok(Some(
			String::from_utf8_lossy(&out.stderr).trim().to_string(),
		))
	}
}

/// Run `cargo fmt`, returning `Ok(None)` on success or `Ok(Some(stderr))` if rustfmt failed.
pub(super) async fn run_fmt_internal() -> Result<Option<String>, ToolExecutionError> {
	let _lock = active_cargo_lock().lock_owned().await;
	run_fmt_unlocked().await
}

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

// ── Scheduled / Coalesced / Cached Verification Pipeline ─────────────────────

#[derive(Debug, Clone)]
pub(crate) struct VerifyRunOutcome {
	pub ok: bool,
	pub failure_output: Option<String>,
	pub warnings: usize,
	pub passed_tests: usize,
	pub diagnostic_entries: Vec<String>,
	pub omitted_diag_samples: usize,
	pub steps: Vec<String>,
	pub raw_output: String,
}

#[derive(Debug, Default)]
struct FullVerifyStamp {
	accepted: bool,
	source_revision: Option<SourceRevision>,
}

/// Bind a successful full run to source bytes hashed between identical live snapshots.
/// The tracker generation check remains the final atomic fence against tracked mutations.
fn stamp_full_verify_source(
	active_root: &Path,
	tracker: &VerificationTracker,
	toolchain: &str,
	expected_gen: u64,
	stable: &WorkspaceVerifySnapshot,
) -> FullVerifyStamp {
	let candidate = source_revision_at(active_root);
	if candidate.is_some() {
		let recheck = capture_workspace_snapshot(active_root, tracker, toolchain);
		if recheck.generation != expected_gen
			|| recheck.revision != stable.revision
			|| recheck.content_fingerprint != stable.content_fingerprint
		{
			return FullVerifyStamp::default();
		}
	}
	let accepted = tracker.record_full_verify_for_gen(expected_gen, candidate.clone());
	FullVerifyStamp {
		accepted,
		source_revision: accepted.then_some(candidate).flatten(),
	}
}

fn source_revision_suffix(source_revision: Option<&SourceRevision>) -> String {
	source_revision
		.map(|revision| format!(" source_rev={}", revision.fingerprint))
		.unwrap_or_default()
}

fn try_validated_cache_hit(
	scheduler: &VerifyScheduler,
	active_root: &Path,
	tracker: &VerificationTracker,
	toolchain: &str,
	params: &VerifyCommandParams,
) -> Option<String> {
	let snap = capture_workspace_snapshot(active_root, tracker, toolchain);
	let key = VerifyCacheKey::from_snapshot(&snap, params, VerifySuiteKind::FullVerify);
	let manifest = scheduler.lookup(&key, &snap)?;

	// Re-validate live revision, dirty content fingerprint, and verification generation.
	let recheck = capture_workspace_snapshot(active_root, tracker, toolchain);
	if !manifest.matches_snapshot(&recheck, params) {
		return None;
	}
	let stamp = stamp_full_verify_source(
		active_root,
		tracker,
		toolchain,
		recheck.generation,
		&recheck,
	);
	if !stamp.accepted {
		return None;
	}

	let mut steps = manifest.steps.clone();
	steps.push("cached".to_string());
	let mut out = format!(
		"cargo verify: ok ({}) {}{}",
		steps.join(" · "),
		verify_badge(),
		source_revision_suffix(stamp.source_revision.as_ref())
	);
	let _ = append_bounded_diagnostics_tracked(&mut out, &manifest.diagnostic_entries);
	Some(out)
}

fn render_verify_success(
	outcome: &VerifyRunOutcome,
	badge: &str,
	prefix: &str,
	source_revision: Option<&SourceRevision>,
) -> String {
	let mut out = format!(
		"{prefix}: ok ({}) {badge}{}",
		outcome.steps.join(" · "),
		source_revision_suffix(source_revision)
	);
	let mut truncated = outcome.omitted_diag_samples > 0;
	if append_bounded_diagnostics_tracked(&mut out, &outcome.diagnostic_entries) {
		truncated = true;
	}
	if truncated && !outcome.raw_output.is_empty() {
		let saved = persist_overflow_output("verify", &outcome.raw_output);
		append_overflow_pointer(&mut out, saved.as_deref());
	}
	out
}

pub(crate) async fn execute_cargo_verify_scheduled<F, Fut>(
	scheduler: &VerifyScheduler,
	cache_enabled: bool,
	toolchain: &str,
	auto_fmt: bool,
	use_clippy: bool,
	filter: Option<&str>,
	runner: F,
) -> Result<String, ToolExecutionError>
where
	F: FnOnce() -> Fut,
	Fut: Future<Output = Result<VerifyRunOutcome, ToolExecutionError>>,
{
	let trimmed_filter = filter.map(str::trim).filter(|s| !s.is_empty());
	let active_root = workspace_root();
	let tracker = active_verify_tracker();

	// Filtered/targeted verification never uses or populates full-suite cache, never clears
	// full dirty state, and never emits `[workspace verified ✓]`.
	if let Some(filter_str) = trimmed_filter {
		let _cargo_guard = active_cargo_lock().lock_owned().await;
		let outcome = runner().await?;
		drop(_cargo_guard);
		if !outcome.ok {
			return Ok(outcome.failure_output.unwrap_or_default());
		}
		let prefix = format!("cargo verify (targeted `{filter_str}`)");
		return Ok(render_verify_success(
			&outcome,
			targeted_verify_badge(),
			&prefix,
			None,
		));
	}

	if !cache_enabled {
		let _cargo_guard = active_cargo_lock().lock_owned().await;
		let pre_snap = capture_workspace_snapshot(&active_root, &tracker, toolchain);
		let start_gen = pre_snap.generation;
		let outcome = runner().await?;
		drop(_cargo_guard);
		if !outcome.ok {
			return Ok(outcome.failure_output.unwrap_or_default());
		}
		let post_snap = capture_workspace_snapshot(&active_root, &tracker, toolchain);
		let fingerprint_consistent =
			auto_fmt || post_snap.content_fingerprint == pre_snap.content_fingerprint;
		let stamp = if post_snap.generation == start_gen
			&& post_snap.revision == pre_snap.revision
			&& fingerprint_consistent
		{
			stamp_full_verify_source(&active_root, &tracker, toolchain, start_gen, &post_snap)
		} else {
			FullVerifyStamp::default()
		};
		return Ok(render_verify_success(
			&outcome,
			verify_badge(),
			"cargo verify",
			stamp.source_revision.as_ref(),
		));
	}

	let params = VerifyCommandParams {
		auto_fmt,
		clippy: use_clippy,
		filter: None,
		all_targets: true,
		nocapture: false,
		fmt_scope: compute_fmt_scope_signature(&active_root, auto_fmt),
	};

	if let Some(hit) =
		try_validated_cache_hit(scheduler, &active_root, &tracker, toolchain, &params)
	{
		return Ok(hit);
	}

	// Coalesce concurrent identical full-suite `cargo_verify` calls via a per-key async gate.
	// Lock ordering is strictly `inflight_gate(key) -> active_cargo_lock()`, preventing deadlock.
	let initial_snap = capture_workspace_snapshot(&active_root, &tracker, toolchain);
	let initial_key =
		VerifyCacheKey::from_snapshot(&initial_snap, &params, VerifySuiteKind::FullVerify);
	let _gate_guard = scheduler.gate_for(&initial_key).lock_owned().await;

	// A follower waking after the leader finishes re-snapshots (picking up any `cargo fmt`
	// formatting applied by the leader) and consumes the newly cached manifest without re-running Cargo.
	if let Some(hit) =
		try_validated_cache_hit(scheduler, &active_root, &tracker, toolchain, &params)
	{
		return Ok(hit);
	}

	let _cargo_guard = active_cargo_lock().lock_owned().await;
	if let Some(hit) =
		try_validated_cache_hit(scheduler, &active_root, &tracker, toolchain, &params)
	{
		return Ok(hit);
	}

	let pre_snap = capture_workspace_snapshot(&active_root, &tracker, toolchain);
	let start_gen = pre_snap.generation;
	let outcome = runner().await?;
	drop(_cargo_guard);

	if !outcome.ok {
		return Ok(outcome.failure_output.unwrap_or_default());
	}

	let post_snap = capture_workspace_snapshot(&active_root, &tracker, toolchain);
	let fingerprint_consistent =
		auto_fmt || post_snap.content_fingerprint == pre_snap.content_fingerprint;
	let snapshot_consistent = post_snap.generation == start_gen
		&& post_snap.revision == pre_snap.revision
		&& fingerprint_consistent;
	let stamp = if snapshot_consistent {
		stamp_full_verify_source(&active_root, &tracker, toolchain, start_gen, &post_snap)
	} else {
		FullVerifyStamp::default()
	};
	if stamp.accepted {
		// Store ONLY under `post_snap` so a `cargo fmt`-mutated run is never reusable under
		// its unformatted pre-fmt fingerprint!
		let post_key =
			VerifyCacheKey::from_snapshot(&post_snap, &params, VerifySuiteKind::FullVerify);
		let manifest = VerifyManifest {
			schema_version: VERIFY_CACHE_SCHEMA_VERSION,
			key: post_key,
			warnings: outcome.warnings,
			passed_tests: outcome.passed_tests,
			diagnostic_entries: outcome.diagnostic_entries.clone(),
			steps: outcome.steps.clone(),
			recorded_unix_ms: now_unix_ms(),
		};
		scheduler.store(manifest, &post_snap);
	}

	Ok(render_verify_success(
		&outcome,
		verify_badge(),
		"cargo verify",
		stamp.source_revision.as_ref(),
	))
}

async fn run_live_cargo_verify_pipeline(
	auto_fmt: bool,
	use_clippy: bool,
	trimmed_filter: Option<&str>,
) -> Result<VerifyRunOutcome, ToolExecutionError> {
	let mut steps = Vec::new();

	if auto_fmt {
		if let Some(err) = run_fmt_unlocked().await? {
			return Ok(VerifyRunOutcome {
				ok: false,
				failure_output: Some(format!(
					"cargo verify: failed during `cargo fmt`\n{err}"
				)),
				warnings: 0,
				passed_tests: 0,
				diagnostic_entries: Vec::new(),
				omitted_diag_samples: 0,
				steps,
				raw_output: err,
			});
		}
		steps.push("fmt ✓".to_string());
	}

	if !use_clippy && trimmed_filter.is_none() {
		let (ok, report, summary, rendered, raw) = run_fused_verify_test_unlocked().await?;
		if !ok {
			return Ok(VerifyRunOutcome {
				ok: false,
				failure_output: Some(rendered),
				warnings: report.warnings,
				passed_tests: summary.passed,
				diagnostic_entries: report.entries,
				omitted_diag_samples: report.omitted_samples,
				steps,
				raw_output: raw,
			});
		}
		steps.push(format!("check ✓ ({} warnings)", report.warnings));
		steps.push(format!("test ✓ ({} passed)", summary.passed));
		Ok(VerifyRunOutcome {
			ok: true,
			failure_output: None,
			warnings: report.warnings,
			passed_tests: summary.passed,
			diagnostic_entries: report.entries,
			omitted_diag_samples: report.omitted_samples,
			steps,
			raw_output: raw,
		})
	} else {
		let check_label = if use_clippy {
			"cargo clippy"
		} else {
			"cargo check"
		};
		let (check_ok, report, stderr, check_raw) =
			run_check_unlocked(true, use_clippy).await?;
		if !check_ok {
			return Ok(VerifyRunOutcome {
				ok: false,
				failure_output: Some(format_check_output_with_overflow(
					check_label,
					false,
					&report,
					&stderr,
					Some(&check_raw),
				)),
				warnings: report.warnings,
				passed_tests: 0,
				diagnostic_entries: report.entries,
				omitted_diag_samples: report.omitted_samples,
				steps,
				raw_output: check_raw,
			});
		}
		steps.push(format!(
			"{} ✓ ({} warnings)",
			if use_clippy { "clippy" } else { "check" },
			report.warnings
		));

		let (test_ok, test_summary, test_rendered, test_raw) =
			run_test_unlocked(trimmed_filter, false).await?;
		let combined_raw = combine_raw_streams(&check_raw, &test_raw);
		if !test_ok {
			return Ok(VerifyRunOutcome {
				ok: false,
				failure_output: Some(test_rendered),
				warnings: report.warnings,
				passed_tests: test_summary.passed,
				diagnostic_entries: report.entries,
				omitted_diag_samples: report.omitted_samples,
				steps,
				raw_output: combined_raw,
			});
		}
		if trimmed_filter.is_some() {
			steps.push(format!("targeted test ✓ ({} passed)", test_summary.passed));
		} else {
			steps.push(format!("test ✓ ({} passed)", test_summary.passed));
		}
		Ok(VerifyRunOutcome {
			ok: true,
			failure_output: None,
			warnings: report.warnings,
			passed_tests: test_summary.passed,
			diagnostic_entries: report.entries,
			omitted_diag_samples: report.omitted_samples,
			steps,
			raw_output: combined_raw,
		})
	}
}

/// Full verification pipeline: `cargo fmt` + check + test.
///
/// The default path fuses check and test into one `cargo test` invocation, caches green
/// full-suite manifests keyed by revision + workspace content fingerprint + generation, and
/// coalesces concurrent identical invocations. `clippy: true` or an explicit test `filter`
/// retains the separate `cargo check --all-targets` phase; filtered runs are labeled targeted
/// and never satisfy full verification.
#[rig::rig_tool(
	description = "Run cargo fmt + check + test. Short-circuits on error or marks '[workspace verified ✓]'.",
	params(
		auto_fmt = "Run fmt first (default: true)",
		clippy = "Run clippy instead of check (default: false)",
		filter = "Optional test filter"
	)
)]
pub async fn cargo_verify(
	auto_fmt: Option<bool>,
	clippy: Option<bool>,
	filter: Option<String>,
) -> Result<String, ToolExecutionError> {
	let do_fmt = auto_fmt.unwrap_or(true);
	let use_clippy = clippy.unwrap_or(false);
	let trimmed_filter = filter.as_deref().map(str::trim).filter(|s| !s.is_empty());
	let cache_enabled = !is_verify_cache_disabled();
	let toolchain = active_toolchain_identity();

	execute_cargo_verify_scheduled(
		&GLOBAL_VERIFY_SCHEDULER,
		cache_enabled,
		&toolchain,
		do_fmt,
		use_clippy,
		trimmed_filter,
		|| run_live_cargo_verify_pipeline(do_fmt, use_clippy, trimmed_filter),
	)
	.await
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::build_info::source_revision_at;
	use crate::loop_v1::paths::CanonicalizeExt;
	use crate::loop_v1::tools::workspace::{
		SwarmTaskContext, cargo_lock_for_target_dir, with_task_workspace,
	};
	use std::sync::{
		Arc,
		atomic::{AtomicUsize, Ordering},
	};

	static CARGO_TEST_SEQ: AtomicUsize = AtomicUsize::new(1);

	fn create_temp_workspace(prefix: &str) -> std::path::PathBuf {
		let seq = CARGO_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
		let dir = std::env::temp_dir().join(format!(
			"loop_cargo_verify_{prefix}_{}_{seq}",
			std::process::id()
		));
		std::fs::create_dir_all(dir.join("src")).unwrap();
		std::fs::write(dir.join("build.rs"), "fn main() {}\n").unwrap();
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

	fn ok_seam_outcome(passed_tests: usize) -> VerifyRunOutcome {
		VerifyRunOutcome {
			ok: true,
			failure_output: None,
			warnings: 0,
			passed_tests,
			diagnostic_entries: Vec::new(),
			omitted_diag_samples: 0,
			steps: vec![
				"fmt ✓".to_string(),
				"check ✓ (0 warnings)".to_string(),
				format!("test ✓ ({passed_tests} passed)"),
			],
			raw_output: String::new(),
		}
	}

	#[test]
	fn env_timeout_falls_back_to_default_for_unset_or_zero() {
		assert_eq!(
			env_timeout("LOOP_NONEXISTENT_TIMEOUT_TEST_VAR", 180),
			Duration::from_secs(180)
		);
	}

	#[cfg(unix)]
	#[tokio::test]
	async fn process_group_guard_terminates_hung_subprocess_on_timeout() {
		let mut cmd = Command::new("sh");
		cmd.args(["-c", "sleep 30"])
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.kill_on_drop(true)
			.process_group(0);

		let child = cmd.spawn().unwrap();
		let tree = ProcessTree::new(&child);

		let timed =
			tokio::time::timeout(Duration::from_millis(80), child.wait_with_output()).await;
		assert!(timed.is_err(), "sleep 30 must time out after 80ms");
		drop(tree);
	}

	#[cfg(windows)]
	#[tokio::test]
	async fn process_tree_guard_runs_on_a_hung_command() {
		let mut cmd = Command::new("cmd");
		cmd.args(["/C", "ping -n 30 127.0.0.1"])
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.kill_on_drop(true);

		let mut child = cmd.spawn().unwrap();
		let tree = ProcessTree::new(&child);
		let timed = tokio::time::timeout(Duration::from_millis(1500), child.wait()).await;
		assert!(timed.is_err(), "30 pings must take longer than 1.5s");
		drop(tree);
	}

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

	#[test]
	fn scoped_fmt_collector_only_returns_owned_rust_files() {
		let unique = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.unwrap()
			.as_nanos();
		let tmp = std::env::temp_dir().join(format!("loop-scoped-fmt-{unique}"));
		std::fs::create_dir_all(tmp.join("src/owned")).unwrap();
		std::fs::create_dir_all(tmp.join("src/other")).unwrap();
		std::fs::write(tmp.join("src/owned/a.rs"), "pub fn a() {}\n").unwrap();
		std::fs::write(tmp.join("src/owned/notes.md"), "# notes\n").unwrap();
		std::fs::write(tmp.join("src/other/b.rs"), "pub fn b() {}\n").unwrap();
		let canon = tmp.canonicalize_plain().unwrap();

		let scope = crate::loop_v1::swarm::worktree::TaskScope::try_for_workspace(
			&canon,
			["src/owned"],
			Vec::<String>::new(),
		)
		.unwrap();
		let mut files = Vec::new();
		collect_scoped_rust_files(&canon, &canon, &scope, &mut files);
		assert_eq!(files, vec!["src/owned/a.rs".to_string()]);

		let docs_only = crate::loop_v1::swarm::worktree::TaskScope::try_for_workspace(
			&canon,
			["src/owned/notes.md"],
			Vec::<String>::new(),
		)
		.unwrap();
		let mut docs_files = Vec::new();
		collect_scoped_rust_files(&canon, &canon, &docs_only, &mut docs_files);
		assert!(docs_files.is_empty());

		let _ = std::fs::remove_dir_all(&canon);
	}

	#[tokio::test]
	async fn concurrent_identical_cargo_verify_calls_coalesce_to_single_execution_via_seam() {
		let ws = create_temp_workspace("coalesce");
		let cache_file = ws.join(".git/loop/verify_cache.json");
		let scheduler = Arc::new(VerifyScheduler::with_limits_and_path(
			16,
			16,
			Some(cache_file),
		));
		let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(ws.clone());
		ctx.verify.record_mutation("src/lib.rs");
		assert!(ctx.verify.needs_verification());

		let invocations = Arc::new(AtomicUsize::new(0));
		let leader_entered = Arc::new(tokio::sync::Notify::new());
		let release_leader = Arc::new(tokio::sync::Notify::new());

		let mut handles = Vec::new();
		for _ in 0..6 {
			let sched = Arc::clone(&scheduler);
			let task_ctx = ctx.clone();
			let calls = Arc::clone(&invocations);
			let entered = Arc::clone(&leader_entered);
			let release = Arc::clone(&release_leader);

			handles.push(tokio::spawn(async move {
				with_task_workspace(task_ctx, async move {
					execute_cargo_verify_scheduled(
						&sched,
						true,
						"rustc-coalesce-test",
						true,
						false,
						None,
						|| async move {
							calls.fetch_add(1, Ordering::SeqCst);
							entered.notify_one();
							release.notified().await;
							Ok(ok_seam_outcome(9))
						},
					)
					.await
					.unwrap()
				})
				.await
			}));
		}

		// Wait until the single leader enters the Cargo seam, give followers a yield window to queue on the gate, then release.
		leader_entered.notified().await;
		tokio::time::sleep(Duration::from_millis(25)).await;
		release_leader.notify_waiters();

		let mut outputs = Vec::new();
		for handle in handles {
			outputs.push(handle.await.unwrap());
		}

		assert_eq!(
			invocations.load(Ordering::SeqCst),
			1,
			"all 6 concurrent identical verify calls must coalesce into 1 runner invocation"
		);
		for out in &outputs {
			assert!(
				out.contains("[workspace verified ✓]"),
				"unexpected output: {out}"
			);
		}
		let cached_count = outputs.iter().filter(|o| o.contains("cached")).count();
		assert_eq!(
			cached_count, 5,
			"all 5 followers must consume the cached manifest"
		);
		assert!(!ctx.verify.needs_verification());

		let _ = std::fs::remove_dir_all(&ws);
	}

	#[tokio::test]
	async fn filtered_verify_is_labeled_targeted_never_cached_and_never_satisfies_full_verify()
	{
		let ws = create_temp_workspace("filtered");
		let cache_file = ws.join(".git/loop/verify_cache.json");
		let scheduler = VerifyScheduler::with_limits_and_path(16, 16, Some(cache_file));
		let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(ws.clone());
		ctx.verify.record_mutation("src/lib.rs");
		assert!(ctx.verify.needs_verification());

		let invocations = Arc::new(AtomicUsize::new(0));

		with_task_workspace(ctx.clone(), async {
			// 1. Targeted/filtered run succeeds, but must NOT emit `[workspace verified ✓]`
			//    and must NOT clear full dirty state or populate full-suite cache.
			let targeted_out = execute_cargo_verify_scheduled(
				&scheduler,
				true,
				"rustc-filter-test",
				true,
				false,
				Some("smoke_subset"),
				|| {
					let c = Arc::clone(&invocations);
					async move {
						c.fetch_add(1, Ordering::SeqCst);
						active_verify_tracker().record_test_for_gen(
							true,
							true,
							active_verify_tracker().current_generation(),
						);
						Ok(VerifyRunOutcome {
							ok: true,
							failure_output: None,
							warnings: 0,
							passed_tests: 2,
							diagnostic_entries: Vec::new(),
							omitted_diag_samples: 0,
							steps: vec![
								"fmt ✓".to_string(),
								"check ✓ (0 warnings)".to_string(),
								"targeted test ✓ (2 passed)".to_string(),
							],
							raw_output: String::new(),
						})
					}
				},
			)
			.await
			.unwrap();

			assert!(targeted_out.contains("targeted"));
			assert!(!targeted_out.contains("[workspace verified ✓]"));
			assert!(active_verify_tracker().verified_source_revision().is_none());
			assert!(!targeted_out.contains("source_rev="));
			assert!(
				active_verify_tracker().needs_verification(),
				"filtered verify must never clear full workspace dirty state"
			);
			assert_eq!(
				scheduler.memory_len(),
				0,
				"filtered verify must never be cached"
			);

			// 2. Subsequent full verify MUST invoke Cargo seam and only then emit `[workspace verified ✓]`.
			let full_out = execute_cargo_verify_scheduled(
				&scheduler,
				true,
				"rustc-filter-test",
				true,
				false,
				None,
				|| {
					let c = Arc::clone(&invocations);
					async move {
						c.fetch_add(1, Ordering::SeqCst);
						Ok(ok_seam_outcome(14))
					}
				},
			)
			.await
			.unwrap();

			assert_eq!(invocations.load(Ordering::SeqCst), 2);
			assert!(full_out.contains("[workspace verified ✓]"));
			assert!(!active_verify_tracker().needs_verification());
		})
		.await;

		let _ = std::fs::remove_dir_all(&ws);
	}

	#[tokio::test]
	async fn cache_invalidates_on_edit_generation_worktree_and_never_caches_failures_or_prefmt_state()
	 {
		let ws_a = create_temp_workspace("inval_a");
		let ws_b = create_temp_workspace("inval_b");
		let shared_persist = ws_a.join(".git/loop/verify_cache.json");
		let scheduler =
			VerifyScheduler::with_limits_and_path(16, 16, Some(shared_persist.clone()));

		let unformatted = "pub fn answer( ) -> i32 { 42 }\n";
		let formatted = "pub fn answer() -> i32 {\n\t42\n}\n";
		std::fs::write(ws_a.join("src/lib.rs"), unformatted).unwrap();

		let ctx_a = SwarmTaskContext::new_root(1, 4).with_worktree(ws_a.clone());
		let calls = Arc::new(AtomicUsize::new(0));

		with_task_workspace(ctx_a.clone(), async {
			// 1. Failing run must NEVER be cached.
			let fail_out = execute_cargo_verify_scheduled(
				&scheduler,
				true,
				"rustc-inval-test",
				true,
				false,
				None,
				|| {
					let c = Arc::clone(&calls);
					async move {
						c.fetch_add(1, Ordering::SeqCst);
						Ok(VerifyRunOutcome {
							ok: false,
							failure_output: Some("cargo check: failed".to_string()),
							warnings: 0,
							passed_tests: 0,
							diagnostic_entries: Vec::new(),
							omitted_diag_samples: 0,
							steps: Vec::new(),
							raw_output: String::new(),
						})
					}
				},
			)
			.await
			.unwrap();
			assert_eq!(fail_out, "cargo check: failed");
			assert_eq!(scheduler.memory_len(), 0);

			// 2. `auto_fmt: true` run that mutates `src/lib.rs` to `formatted` caches ONLY under
			//    the post-fmt fingerprint, never under the pre-fmt fingerprint!
			let ws_for_fmt = ws_a.clone();
			let fmt_run = execute_cargo_verify_scheduled(
				&scheduler,
				true,
				"rustc-inval-test",
				true,
				false,
				None,
				|| {
					let c = Arc::clone(&calls);
					async move {
						c.fetch_add(1, Ordering::SeqCst);
						std::fs::write(ws_for_fmt.join("src/lib.rs"), formatted).unwrap();
						Ok(ok_seam_outcome(5))
					}
				},
			)
			.await
			.unwrap();
			assert_eq!(calls.load(Ordering::SeqCst), 2);
			assert!(fmt_run.contains("[workspace verified ✓]"));
			assert!(!fmt_run.contains("cached"));
			let stamped = active_verify_tracker().verified_source_revision().unwrap();
			assert_eq!(stamped, source_revision_at(&ws_a).unwrap());
			assert!(fmt_run.contains(&format!("source_rev={}", stamped.fingerprint)));

			// Immediate repeat on post-fmt tree is a cache HIT (does NOT invoke runner).
			let hit_out = execute_cargo_verify_scheduled(
				&scheduler,
				true,
				"rustc-inval-test",
				true,
				false,
				None,
				|| {
					let c = Arc::clone(&calls);
					async move {
						c.fetch_add(1, Ordering::SeqCst);
						Ok(ok_seam_outcome(5))
					}
				},
			)
			.await
			.unwrap();
			assert_eq!(calls.load(Ordering::SeqCst), 2);
			assert!(hit_out.contains("cached"));
			assert!(hit_out.contains("[workspace verified ✓]"));
			let hit_revision = active_verify_tracker().verified_source_revision().unwrap();
			assert_eq!(hit_revision, source_revision_at(&ws_a).unwrap());
			assert!(hit_out.contains(&format!("source_rev={}", hit_revision.fingerprint)));

			// Reverting disk back to `unformatted` MUST MISS (pre-fmt state was never cached!).
			std::fs::write(ws_a.join("src/lib.rs"), unformatted).unwrap();
			let ws_for_fmt2 = ws_a.clone();
			let rerun_unformatted = execute_cargo_verify_scheduled(
				&scheduler,
				true,
				"rustc-inval-test",
				true,
				false,
				None,
				|| {
					let c = Arc::clone(&calls);
					async move {
						c.fetch_add(1, Ordering::SeqCst);
						std::fs::write(ws_for_fmt2.join("src/lib.rs"), formatted).unwrap();
						Ok(ok_seam_outcome(5))
					}
				},
			)
			.await
			.unwrap();
			assert_eq!(
				calls.load(Ordering::SeqCst),
				3,
				"unformatted pre-fmt fingerprint must never hit the post-fmt cache entry"
			);
			assert!(!rerun_unformatted.contains("cached"));

			// 3. Clearing in-memory cache still hits persistent cache on disk and restores tracker state.
			scheduler.clear_memory();
			let disk_hit = execute_cargo_verify_scheduled(
				&scheduler,
				true,
				"rustc-inval-test",
				true,
				false,
				None,
				|| {
					let c = Arc::clone(&calls);
					async move {
						c.fetch_add(1, Ordering::SeqCst);
						Ok(ok_seam_outcome(5))
					}
				},
			)
			.await
			.unwrap();
			assert_eq!(calls.load(Ordering::SeqCst), 3);
			assert!(disk_hit.contains("cached"));

			// 4. Disable switch (`cache_enabled = false`) bypasses cache.
			let disabled_out = execute_cargo_verify_scheduled(
				&scheduler,
				false,
				"rustc-inval-test",
				true,
				false,
				None,
				|| {
					let c = Arc::clone(&calls);
					async move {
						c.fetch_add(1, Ordering::SeqCst);
						Ok(ok_seam_outcome(5))
					}
				},
			)
			.await
			.unwrap();
			assert_eq!(calls.load(Ordering::SeqCst), 4);
			assert!(!disabled_out.contains("cached"));

			// 5. Verification generation bump (`record_mutation`) invalidates cache even before disk changes.
			active_verify_tracker().record_mutation("src/lib.rs");
			let gen_miss = execute_cargo_verify_scheduled(
				&scheduler,
				true,
				"rustc-inval-test",
				true,
				false,
				None,
				|| {
					let c = Arc::clone(&calls);
					async move {
						c.fetch_add(1, Ordering::SeqCst);
						Ok(ok_seam_outcome(5))
					}
				},
			)
			.await
			.unwrap();
			assert_eq!(calls.load(Ordering::SeqCst), 5);
			assert!(!gen_miss.contains("cached"));
			assert!(!active_verify_tracker().needs_verification());
		})
		.await;

		// 6. Another worktree (`ws_b`) with identical file contents must NEVER reuse `ws_a`'s cache entry.
		let ctx_b = SwarmTaskContext::new_root(1, 4).with_worktree(ws_b.clone());
		with_task_workspace(ctx_b, async {
			let other_wt_out = execute_cargo_verify_scheduled(
				&scheduler,
				true,
				"rustc-inval-test",
				true,
				false,
				None,
				|| {
					let c = Arc::clone(&calls);
					async move {
						c.fetch_add(1, Ordering::SeqCst);
						Ok(ok_seam_outcome(5))
					}
				},
			)
			.await
			.unwrap();
			assert_eq!(
				calls.load(Ordering::SeqCst),
				6,
				"distinct worktree root must never reuse another worktree's cached verification"
			);
			assert!(!other_wt_out.contains("cached"));
		})
		.await;

		let _ = std::fs::remove_dir_all(&ws_a);
		let _ = std::fs::remove_dir_all(&ws_b);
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
	#[test]
	fn stale_generation_refuses_source_revision_stamp() {
		let tracker = VerificationTracker::new();
		tracker.record_mutation("src/lib.rs");
		let revision = crate::loop_v1::build_info::SourceRevision::new("fnv1a64:test", 1);
		assert!(!tracker.record_full_verify_for_gen(0, Some(revision)));
		assert!(tracker.verified_source_revision().is_none());
	}
}
