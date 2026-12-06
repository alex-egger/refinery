//! The scheduled, coalesced, and cached full verification pipeline and the `cargo_verify` tool.

use std::{future::Future, path::Path};

use rig::tool::ToolExecutionError;

use crate::loop_v1::build_info::{SourceRevision, source_revision_at};
use crate::loop_v1::tools::workspace::{
	VerificationTracker, active_cargo_lock, active_verify_tracker, workspace_root,
};

use super::check::run_check_unlocked;
use super::diagnostics::{
	append_bounded_diagnostics_tracked, append_overflow_pointer,
	format_check_output_with_overflow, persist_overflow_output, targeted_verify_badge,
	verify_badge,
};
use super::fmt::{compute_fmt_scope_signature, run_fmt_unlocked};
use super::manifest::{
	GLOBAL_VERIFY_SCHEDULER, VERIFY_CACHE_SCHEMA_VERSION, VerifyCacheKey, VerifyCommandParams,
	VerifyManifest, VerifyScheduler, VerifySuiteKind, WorkspaceVerifySnapshot,
	active_toolchain_identity, capture_workspace_snapshot, is_verify_cache_disabled,
	now_unix_ms,
};
use super::run::combine_raw_streams;
use super::test::{run_fused_verify_test_unlocked, run_test_unlocked};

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
	use super::super::tests::create_temp_workspace;
	use super::*;
	use crate::loop_v1::build_info::source_revision_at;
	use crate::loop_v1::tools::workspace::{SwarmTaskContext, with_task_workspace};
	use std::sync::{
		Arc,
		atomic::{AtomicUsize, Ordering},
	};
	use std::time::Duration;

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
}
