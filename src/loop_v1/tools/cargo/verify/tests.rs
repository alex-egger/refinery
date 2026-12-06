//! Tests for the scheduled verify pipeline: concurrent coalescing, targeted-run labeling,
//! and cache invalidation on edits, generations, and worktrees.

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
async fn filtered_verify_is_labeled_targeted_never_cached_and_never_satisfies_full_verify() {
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
