//! Crash, resume, corruption, backup, lock, and prune-failure tests with fake verifiers.

use super::*;

use std::collections::HashSet;

use crate::{
	refinery::journal::{self, JournalPhase},
	refinery_guards::{list_backup_refs, refinery_tip},
	worktree::{list_managed_worktrees, resolve_repo_layout, run_git},
};

type CallLog = Arc<Mutex<Vec<Option<String>>>>;

/// Records every verification call; can reject or panic at an exact filter (`None` = full suite).
fn fake_verifier(
	calls: CallLog,
	reject_filter: Option<&'static str>,
	panic_filter: Option<Option<&'static str>>,
) -> impl for<'a> Fn(&'a Path, Option<&'a str>) -> VerifyFuture<'a> + Send + Sync {
	move |_: &Path, filter: Option<&str>| -> VerifyFuture<'_> {
		let calls = Arc::clone(&calls);
		let filter = filter.map(str::to_string);
		let reject_filter = reject_filter.map(str::to_string);
		Box::pin(async move {
			let as_str = filter.as_deref();
			calls.lock().expect("call log lock").push(filter.clone());
			if panic_filter.is_some_and(|expected| expected == as_str) {
				panic!("simulated Refinery crash at {filter:?}");
			}
			if reject_filter.is_some_and(|expected| Some(expected.as_str()) == as_str) {
				return Err(format!("rejected {filter:?}").into());
			}
			Ok(())
		})
	}
}

fn refinery_tip_sha(repo_root: &Path) -> String {
	run_git(repo_root, &["rev-parse", "refs/heads/loop/refinery"])
		.expect("refinery tip exists")
}

fn load_entry(crate_dir: &Path) -> journal::JournalEntry {
	let layout = resolve_repo_layout(crate_dir).expect("repo layout");
	journal::load_journal(&journal::journal_path(&layout))
		.expect("journal loads")
		.expect("journal exists")
}
#[tokio::test]
async fn interrupted_integration_is_backed_up_and_restarted() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, _) = candidate_with_file(&repo_root, &crate_dir, "crash", "landed.rs");
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let base = head_commit_sha(&repo_root).expect("base head");

	let crashed = tokio::spawn({
		let crate_dir = crate_dir.clone();
		let candidate = candidate.clone();
		async move {
			let verifier = fake_verifier(Arc::new(Mutex::new(Vec::new())), None, Some(None));
			run_refinery_with_verifier(&crate_dir, &[candidate], false, &verifier).await
		}
	});
	assert!(crashed.await.is_err(), "verifier must simulate a crash");

	let entry = load_entry(&crate_dir);
	assert_eq!(entry.phase, JournalPhase::Integrating);
	assert_eq!(entry.base_sha, base);
	let interrupted_tip = refinery_tip_sha(&repo_root);
	assert_ne!(interrupted_tip, base, "integration had started");
	assert_eq!(head_commit_sha(&repo_root).expect("host head"), base);
	assert!(
		list_backup_refs(&layout).expect("backup refs").is_empty(),
		"no backup before recovery"
	);

	let verifier = fake_verifier(Arc::new(Mutex::new(Vec::new())), None, None);
	let outcome = run_refinery_with_verifier(
		&crate_dir,
		std::slice::from_ref(&candidate),
		false,
		&verifier,
	)
	.await
	.expect("recovered run");
	assert!(outcome.fast_forwarded_host, "{}", outcome.summary);
	assert!(crate_dir.join("landed.rs").is_file());
	assert_eq!(load_entry(&crate_dir).phase, JournalPhase::Landed);

	let backups = list_backup_refs(&layout).expect("backup refs after recovery");
	assert_eq!(backups.len(), 1, "{backups:?}");
	assert_eq!(backups[0].1, interrupted_tip);
	assert!(
		backups[0]
			.0
			.starts_with("refs/loop/refinery-backups/integrating-"),
		"{}",
		backups[0].0
	);
	let worktrees = list_managed_worktrees(&crate_dir).expect("worktrees");
	assert!(
		worktrees.iter().any(|wt| wt.branch == candidate.branch),
		"candidate branch/worktree must survive"
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn verified_tip_resumes_acceptance_and_ff_without_rerunning_full_suite() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, _) = candidate_with_file(&repo_root, &crate_dir, "resume", "accepted.rs");
	let candidate = RefineryCandidate {
		acceptance_filter: Some("accept-filter".to_string()),
		..candidate
	};

	let crashed = tokio::spawn({
		let crate_dir = crate_dir.clone();
		let candidate = candidate.clone();
		async move {
			let verifier = fake_verifier(
				Arc::new(Mutex::new(Vec::new())),
				None,
				Some(Some("accept-filter")),
			);
			run_refinery_with_verifier(&crate_dir, &[candidate], false, &verifier).await
		}
	});
	assert!(crashed.await.is_err(), "acceptance must simulate a crash");

	let entry = load_entry(&crate_dir);
	assert_eq!(entry.phase, JournalPhase::Verified);
	let verified_sha = entry.verified_sha.clone().expect("verified SHA");
	assert_eq!(refinery_tip_sha(&repo_root), verified_sha);
	assert_eq!(
		entry.verified_candidates.len(),
		1,
		"resume must use journaled candidates"
	);

	let calls = Arc::new(Mutex::new(Vec::new()));
	let verifier = fake_verifier(Arc::clone(&calls), None, None);
	let outcome = run_refinery_with_verifier(
		&crate_dir,
		std::slice::from_ref(&candidate),
		false,
		&verifier,
	)
	.await
	.expect("resumed run");
	assert!(outcome.fast_forwarded_host, "{}", outcome.summary);
	assert_eq!(
		*calls.lock().expect("call log lock"),
		vec![Some("accept-filter".to_string())],
		"full suite must not rerun on resume"
	);
	assert_eq!(load_entry(&crate_dir).phase, JournalPhase::Landed);
	assert_eq!(
		head_commit_sha(&repo_root).expect("host head"),
		verified_sha
	);

	// A third call is idempotent: the stored outcome is replayed with no verifier calls.
	let calls2 = Arc::new(Mutex::new(Vec::new()));
	let verifier2 = fake_verifier(Arc::clone(&calls2), None, None);
	let replayed = run_refinery_with_verifier(&crate_dir, &[candidate], false, &verifier2)
		.await
		.expect("idempotent replay");
	assert_eq!(replayed.merged_commit, outcome.merged_commit);
	assert!(replayed.fast_forwarded_host);
	assert!(calls2.lock().expect("call log lock").is_empty());
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn rejected_journal_returns_preserved_outcome_without_verification() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, _) = candidate_with_file(&repo_root, &crate_dir, "reject", "rejected.rs");
	let candidate = RefineryCandidate {
		acceptance_filter: Some("reject-filter".to_string()),
		..candidate
	};
	let base = head_commit_sha(&repo_root).expect("base head");
	let first_calls = Arc::new(Mutex::new(Vec::new()));
	let verifier = fake_verifier(Arc::clone(&first_calls), Some("reject-filter"), None);
	let first = run_refinery_with_verifier(
		&crate_dir,
		std::slice::from_ref(&candidate),
		false,
		&verifier,
	)
	.await
	.expect("rejection");
	assert!(!first.fast_forwarded_host);
	assert_eq!(head_commit_sha(&repo_root).expect("host head"), base);
	assert_eq!(load_entry(&crate_dir).phase, JournalPhase::Rejected);

	let calls = Arc::new(Mutex::new(Vec::new()));
	let poison = fake_verifier(Arc::clone(&calls), None, Some(None));
	let preserved = run_refinery_with_verifier(&crate_dir, &[candidate], false, &poison)
		.await
		.expect("preserved rejection");
	assert_eq!(preserved.summary, first.summary);
	assert_eq!(preserved.failed_branches, first.failed_branches);
	assert_eq!(preserved.merged_branches, first.merged_branches);
	assert!(!preserved.fast_forwarded_host);
	assert!(calls.lock().expect("call log lock").is_empty(), "no rerun");
	assert_eq!(load_entry(&crate_dir).phase, JournalPhase::Rejected);
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn stale_rejected_tip_is_backed_up_before_reset() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, _) = candidate_with_file(&repo_root, &crate_dir, "stale", "stale.rs");
	let candidate = RefineryCandidate {
		acceptance_filter: Some("reject-filter".to_string()),
		..candidate
	};
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let base = head_commit_sha(&repo_root).expect("base head");
	let verifier = fake_verifier(
		Arc::new(Mutex::new(Vec::new())),
		Some("reject-filter"),
		None,
	);
	run_refinery_with_verifier(
		&crate_dir,
		std::slice::from_ref(&candidate),
		false,
		&verifier,
	)
	.await
	.expect("first rejection");

	// Simulate a stale tip left behind after the rejection: same tree as base, different commit.
	// `HEAD^{tree}` is git's own revision syntax, not a formatting argument.
	#[allow(clippy::literal_string_with_formatting_args)]
	let tree = run_git(&repo_root, &["rev-parse", "HEAD^{tree}"]).expect("base tree");
	let stale = run_git(
		&repo_root,
		&[
			"-c",
			"user.name=test",
			"-c",
			"user.email=test@example.com",
			"commit-tree",
			&tree,
			"-p",
			&base,
			"-m",
			"stale rejected tip",
		],
	)
	.expect("stale commit");
	let wt = crate::refinery_guards::refinery_worktree_path(&layout);
	run_git(&wt, &["checkout", "-B", "loop/refinery", &stale]).expect("move refinery tip");
	assert_eq!(refinery_tip_sha(&repo_root), stale);
	assert!(
		list_backup_refs(&layout).expect("backups").is_empty(),
		"no backup before recovery"
	);

	let verifier = fake_verifier(Arc::new(Mutex::new(Vec::new())), None, None);
	let outcome = run_refinery_with_verifier(&crate_dir, &[candidate], false, &verifier)
		.await
		.expect("recovered after stale rejection");
	assert!(outcome.fast_forwarded_host, "{}", outcome.summary);
	let backups = list_backup_refs(&layout).expect("backups after recovery");
	assert_eq!(backups.len(), 1, "{backups:?}");
	assert_eq!(backups[0].1, stale);
	assert!(
		load_entry(&crate_dir)
			.backup_ref
			.as_deref()
			.is_some_and(|r| r == backups[0].0)
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn dirty_refinery_worktree_blocks_tip_reset() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, _) = candidate_with_file(&repo_root, &crate_dir, "dirtywt", "dirty.rs");
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let base = head_commit_sha(&repo_root).expect("base head");
	let crashed = tokio::spawn({
		let crate_dir = crate_dir.clone();
		let candidate = candidate.clone();
		async move {
			let verifier = fake_verifier(Arc::new(Mutex::new(Vec::new())), None, Some(None));
			run_refinery_with_verifier(&crate_dir, &[candidate], false, &verifier).await
		}
	});
	assert!(crashed.await.is_err());
	let tip = refinery_tip_sha(&repo_root);
	assert_ne!(tip, base);

	let wt = crate::refinery_guards::refinery_worktree_path(&layout);
	fs::write(wt.join("scratch.txt"), "user work\n").expect("dirty refinery worktree");
	let error = run_refinery_with_verifier(
		&crate_dir,
		&[candidate],
		false,
		&fake_verifier(Arc::new(Mutex::new(Vec::new())), None, Some(None)),
	)
	.await
	.expect_err("dirty worktree must block reset");
	assert!(error.to_string().contains("dirty"), "{error}");
	assert_eq!(refinery_tip_sha(&repo_root), tip, "tip must be preserved");
	assert_eq!(head_commit_sha(&repo_root).expect("host head"), base);
	assert!(
		list_backup_refs(&layout).expect("backups").is_empty(),
		"failed validation must not create a backup ref"
	);
	assert_eq!(load_entry(&crate_dir).phase, JournalPhase::Integrating);
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn corrupt_journal_fails_closed_without_mutation() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, _) = candidate_with_file(&repo_root, &crate_dir, "corrupt", "corrupt.rs");
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let path = journal::journal_path(&layout);
	fs::create_dir_all(path.parent().expect("journal parent")).expect("journal dir");
	fs::write(&path, "{ this is not json").expect("write corrupt journal");
	let before = fs::read(&path).expect("corrupt journal bytes");
	let base = head_commit_sha(&repo_root).expect("base head");

	let error = run_refinery_with_verifier(
		&crate_dir,
		&[candidate],
		false,
		&fake_verifier(Arc::new(Mutex::new(Vec::new())), None, Some(None)),
	)
	.await
	.expect_err("corrupt journal must fail closed");
	assert!(
		error.to_string().contains("corrupt Refinery journal"),
		"{error}"
	);
	assert_eq!(fs::read(&path).expect("journal untouched"), before);
	assert_eq!(head_commit_sha(&repo_root).expect("host head"), base);
	assert!(!layout.worktrees_base.join("_refinery").exists());
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn unsupported_journal_version_fails_closed() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, _) = candidate_with_file(&repo_root, &crate_dir, "version", "version.rs");
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let path = journal::journal_path(&layout);
	fs::create_dir_all(path.parent().expect("journal parent")).expect("journal dir");
	let mut entry = journal::JournalEntry::integrating(
		head_commit_sha(&repo_root).expect("base"),
		vec![candidate.clone()],
		None,
	);
	entry.version = 99;
	fs::write(&path, serde_json::to_vec_pretty(&entry).expect("serialize"))
		.expect("write journal");

	let error = run_refinery_with_verifier(
		&crate_dir,
		&[candidate],
		false,
		&fake_verifier(Arc::new(Mutex::new(Vec::new())), None, Some(None)),
	)
	.await
	.expect_err("unknown journal version must fail closed");
	assert!(
		error.to_string().contains("unsupported version 99"),
		"{error}"
	);
	assert!(!layout.worktrees_base.join("_refinery").exists());
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn held_process_lock_fails_before_any_mutation() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, _) = candidate_with_file(&repo_root, &crate_dir, "locked", "locked.rs");
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let _hold = journal::acquire_refinery_lock(&layout).expect("first lock");
	let base = head_commit_sha(&repo_root).expect("base head");

	let error = run_refinery_with_verifier(
		&crate_dir,
		&[candidate],
		true,
		&fake_verifier(Arc::new(Mutex::new(Vec::new())), None, Some(None)),
	)
	.await
	.expect_err("contending Refinery process must fail");
	assert!(
		error.to_string().contains("another Refinery process holds"),
		"{error}"
	);
	assert!(
		!journal::journal_path(&layout).exists(),
		"journal untouched"
	);
	assert!(!layout.worktrees_base.join("_refinery").exists());
	assert_eq!(head_commit_sha(&repo_root).expect("host head"), base);
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn unknown_unlanded_tip_without_journal_still_fails_closed() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, _) = candidate_with_file(&repo_root, &crate_dir, "legacy", "legacy.rs");
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let base = head_commit_sha(&repo_root).expect("base head");
	// `HEAD^{tree}` is git's own revision syntax, not a formatting argument.
	#[allow(clippy::literal_string_with_formatting_args)]
	let tree = run_git(&repo_root, &["rev-parse", "HEAD^{tree}"]).expect("base tree");
	let unlanded = run_git(
		&repo_root,
		&[
			"-c",
			"user.name=test",
			"-c",
			"user.email=test@example.com",
			"commit-tree",
			&tree,
			"-p",
			&base,
			"-m",
			"legacy unlanded tip",
		],
	)
	.expect("legacy commit");
	run_git(
		&repo_root,
		&["update-ref", "refs/heads/loop/refinery", &unlanded],
	)
	.expect("set unlanded tip");

	let error = run_refinery_with_verifier(
		&crate_dir,
		&[candidate],
		false,
		&fake_verifier(Arc::new(Mutex::new(Vec::new())), None, Some(None)),
	)
	.await
	.expect_err("unknown unlanded tip must be refused");
	assert!(
		error.to_string().contains("Unlanded loop/refinery commits"),
		"{error}"
	);
	assert_eq!(refinery_tip(&layout).expect("tip"), Some(unlanded));
	assert_eq!(head_commit_sha(&repo_root).expect("host head"), base);
	assert!(list_backup_refs(&layout).expect("no backups").is_empty());
	assert!(!journal::journal_path(&layout).exists());
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn prune_failures_are_visible_in_outcome_and_journal() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, _) = candidate_with_file(&repo_root, &crate_dir, "prune", "pruned.rs");
	let branch = candidate.branch.clone();
	let wt_root = candidate.worktree_git_root.clone().expect("worktree path");
	fs::write(wt_root.join("untracked.txt"), "keeps the worktree dirty\n")
		.expect("make prune fail safely");
	let verifier = fake_verifier(Arc::new(Mutex::new(Vec::new())), None, None);

	let outcome = run_refinery_with_verifier(&crate_dir, &[candidate], true, &verifier)
		.await
		.expect("prune failures are non-fatal");
	assert!(outcome.fast_forwarded_host);
	assert!(
		outcome.summary.contains("prune failed"),
		"{}",
		outcome.summary
	);
	assert!(outcome.summary.contains("untracked.txt"));
	assert_eq!(
		load_entry(&crate_dir)
			.outcome
			.expect("landed outcome")
			.summary,
		outcome.summary
	);
	let branches: HashSet<String> = run_git(
		&repo_root,
		&["for-each-ref", "--format=%(refname:short)", "refs/heads/"],
	)
	.expect("branches")
	.lines()
	.map(str::to_string)
	.collect();
	assert!(branches.contains(&branch), "candidate branch never deleted");
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn host_already_at_verified_sha_finishes_idempotently() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, _) = candidate_with_file(&repo_root, &crate_dir, "landed", "landed.rs");
	let verifier = fake_verifier(Arc::new(Mutex::new(Vec::new())), None, None);
	run_refinery_with_verifier(
		&crate_dir,
		std::slice::from_ref(&candidate),
		false,
		&verifier,
	)
	.await
	.expect("first landing");
	let verified_sha = head_commit_sha(&repo_root).expect("landed head");

	// Simulate a crash between the host fast-forward and the Landed journal write.
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let path = journal::journal_path(&layout);
	let mut entry = load_entry(&crate_dir);
	entry.phase = JournalPhase::Verified;
	entry.outcome = None;
	journal::write_journal(&path, &entry).expect("rewrite journal");

	let calls = Arc::new(Mutex::new(Vec::new()));
	let poison = fake_verifier(Arc::clone(&calls), None, Some(None));
	let outcome = run_refinery_with_verifier(&crate_dir, &[candidate], false, &poison)
		.await
		.expect("idempotent finish");
	assert!(outcome.fast_forwarded_host);
	assert_eq!(
		outcome.merged_commit.as_deref(),
		Some(verified_sha.as_str())
	);
	assert!(calls.lock().expect("call log lock").is_empty(), "no rerun");
	assert_eq!(load_entry(&crate_dir).phase, JournalPhase::Landed);
	let _ = fs::remove_dir_all(&repo_root);
}
#[tokio::test]
async fn second_different_convoy_after_landed_journal_runs_fresh() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (first, _) = candidate_with_file(&repo_root, &crate_dir, "first-convoy", "first.rs");
	let first_verifier = fake_verifier(Arc::new(Mutex::new(Vec::new())), None, None);
	let first_outcome =
		run_refinery_with_verifier(&crate_dir, &[first], false, &first_verifier)
			.await
			.expect("first landing");
	assert!(first_outcome.fast_forwarded_host);
	assert_eq!(load_entry(&crate_dir).phase, JournalPhase::Landed);

	// A second Convoy is a different batch: the archived landing outcome must not be replayed.
	let (second, _) =
		candidate_with_file(&repo_root, &crate_dir, "second-convoy", "second.rs");
	let calls = Arc::new(Mutex::new(Vec::new()));
	let verifier = fake_verifier(Arc::clone(&calls), None, None);
	let outcome = run_refinery_with_verifier(
		&crate_dir,
		std::slice::from_ref(&second),
		false,
		&verifier,
	)
	.await
	.expect("fresh batch must not replay the landed outcome");

	assert!(outcome.fast_forwarded_host, "{}", outcome.summary);
	assert_eq!(outcome.merged_branches, vec![second.branch.clone()]);
	assert_ne!(outcome.summary, first_outcome.summary);
	assert!(crate_dir.join("second.rs").is_file());
	assert_eq!(
		*calls.lock().expect("call log lock"),
		vec![None],
		"a fresh Convoy must run its own full suite"
	);
	let entry = load_entry(&crate_dir);
	assert_eq!(entry.phase, JournalPhase::Landed);
	assert_eq!(entry.candidates.len(), 1);
	assert_eq!(entry.candidates[0].branch, second.branch);
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn verified_journal_with_no_landed_candidates_returns_rejection() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, _) =
		candidate_with_file(&repo_root, &crate_dir, "conflicted", "conflicted.rs");
	let base = head_commit_sha(&repo_root).expect("base head");
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let path = journal::journal_path(&layout);

	// Crash state of an all-conflict batch: Verified at the base with zero landed candidates.
	let mut entry =
		journal::JournalEntry::integrating(base.clone(), vec![candidate.clone()], None);
	entry.phase = JournalPhase::Verified;
	entry.verified_sha = Some(base.clone());
	entry.diagnostics = vec![(candidate.branch.clone(), "Git merge conflict".to_string())];
	journal::write_journal(&path, &entry).expect("write verified journal");
	run_git(
		&repo_root,
		&["update-ref", "refs/heads/loop/refinery", &base],
	)
	.expect("point refinery tip at base");

	let calls = Arc::new(Mutex::new(Vec::new()));
	let poison = fake_verifier(Arc::clone(&calls), None, Some(None));
	let outcome = run_refinery_with_verifier(&crate_dir, &[candidate], false, &poison)
		.await
		.expect("no-landed verified journal must resolve instead of erroring forever");
	assert!(!outcome.fast_forwarded_host);
	assert!(outcome.merged_branches.is_empty());
	assert_eq!(outcome.merged_commit, None);
	assert_eq!(outcome.failed_branches.len(), 1);
	assert_eq!(outcome.failed_branches[0].0, entry.candidates[0].branch);
	assert!(
		calls.lock().expect("call log lock").is_empty(),
		"nothing was verified, so nothing should be re-verified"
	);
	assert_eq!(load_entry(&crate_dir).phase, JournalPhase::Rejected);
	assert_eq!(head_commit_sha(&repo_root).expect("host head"), base);
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn verified_commit_ancestor_of_host_head_replays_as_landed() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, _) =
		candidate_with_file(&repo_root, &crate_dir, "advanced", "advanced.rs");
	let verifier = fake_verifier(Arc::new(Mutex::new(Vec::new())), None, None);
	let outcome = run_refinery_with_verifier(
		&crate_dir,
		std::slice::from_ref(&candidate),
		false,
		&verifier,
	)
	.await
	.expect("first landing");
	let verified_sha = outcome.merged_commit.clone().expect("verified SHA");

	// Simulate a crash between the host fast-forward and the Landed journal write, then let the
	// host advance past the verified commit with an unrelated commit.
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let path = journal::journal_path(&layout);
	let mut entry = load_entry(&crate_dir);
	entry.phase = JournalPhase::Verified;
	entry.outcome = None;
	journal::write_journal(&path, &entry).expect("rewrite journal");
	fs::write(
		repo_root.join("after.rs"),
		"pub const AFTER: bool = true;\n",
	)
	.expect("write host change");
	run_git(&repo_root, &["add", "-A"]).expect("stage host change");
	run_git(
		&repo_root,
		&["commit", "--no-gpg-sign", "-m", "host advanced"],
	)
	.expect("commit host change");
	let advanced_head = head_commit_sha(&repo_root).expect("advanced host head");
	assert_ne!(advanced_head, verified_sha);

	let calls = Arc::new(Mutex::new(Vec::new()));
	let poison = fake_verifier(Arc::clone(&calls), None, Some(None));
	let replayed = run_refinery_with_verifier(&crate_dir, &[candidate], false, &poison)
		.await
		.expect("an ancestor verified commit is already landed");
	assert!(replayed.fast_forwarded_host);
	assert_eq!(
		replayed.merged_commit.as_deref(),
		Some(verified_sha.as_str())
	);
	assert!(
		calls.lock().expect("call log lock").is_empty(),
		"no verification was rerun"
	);
	assert_eq!(load_entry(&crate_dir).phase, JournalPhase::Landed);
	assert_eq!(
		head_commit_sha(&repo_root).expect("host head"),
		advanced_head,
		"replay must not move the host"
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn full_candidate_mismatch_prevents_replay() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (first, _) = candidate_with_file(&repo_root, &crate_dir, "journaled", "journaled.rs");
	let verifier = fake_verifier(Arc::new(Mutex::new(Vec::new())), None, None);
	let first_outcome = run_refinery_with_verifier(&crate_dir, &[first], false, &verifier)
		.await
		.expect("first landing");

	let (second, _) = candidate_with_file(&repo_root, &crate_dir, "new-batch", "new-batch.rs");
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let path = journal::journal_path(&layout);
	let mut entry = load_entry(&crate_dir);
	// The branch matches the new batch, but label, worktree, and filter do not: branch-only
	// equality would incorrectly replay the old outcome.
	entry.candidates = vec![RefineryCandidate {
		label: "stale-label".to_string(),
		branch: second.branch.clone(),
		worktree_git_root: Some(repo_root.join("stale-worktree")),
		acceptance_filter: Some("stale-filter".to_string()),
	}];
	journal::write_journal(&path, &entry).expect("rewrite journal");

	let calls = Arc::new(Mutex::new(Vec::new()));
	let verifier = fake_verifier(Arc::clone(&calls), None, None);
	let outcome = run_refinery_with_verifier(
		&crate_dir,
		std::slice::from_ref(&second),
		false,
		&verifier,
	)
	.await
	.expect("fresh run after candidate mismatch");
	assert!(outcome.fast_forwarded_host, "{}", outcome.summary);
	assert_eq!(outcome.merged_branches, vec![second.branch.clone()]);
	assert_ne!(outcome.summary, first_outcome.summary);
	assert!(crate_dir.join("new-batch.rs").is_file());
	assert_eq!(*calls.lock().expect("call log lock"), vec![None]);
	assert_eq!(load_entry(&crate_dir).phase, JournalPhase::Landed);
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn different_convoy_after_advanced_host_archives_landed_tip_and_runs_fresh() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (first, _) = candidate_with_file(&repo_root, &crate_dir, "older", "older.rs");
	let verifier = fake_verifier(Arc::new(Mutex::new(Vec::new())), None, None);
	let first_outcome = run_refinery_with_verifier(&crate_dir, &[first], false, &verifier)
		.await
		.expect("first landing");
	let verified_sha = first_outcome.merged_commit.expect("verified SHA");

	// Landed work plus an unrelated host commit: the old Refinery tip is fully contained in host
	// HEAD, so it can be backed up and advanced instead of blocking the next batch.
	fs::write(
		repo_root.join("later.rs"),
		"pub const LATER: bool = true;\n",
	)
	.expect("write host change");
	run_git(&repo_root, &["add", "-A"]).expect("stage host change");
	run_git(
		&repo_root,
		&["commit", "--no-gpg-sign", "-m", "host advanced"],
	)
	.expect("commit host change");
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	assert!(
		list_backup_refs(&layout)
			.expect("no backups yet")
			.is_empty()
	);

	let (second, _) =
		candidate_with_file(&repo_root, &crate_dir, "later-batch", "later-batch.rs");
	let calls = Arc::new(Mutex::new(Vec::new()));
	let verifier = fake_verifier(Arc::clone(&calls), None, None);
	let outcome = run_refinery_with_verifier(
		&crate_dir,
		std::slice::from_ref(&second),
		false,
		&verifier,
	)
	.await
	.expect("fresh batch after archived landing");
	assert!(outcome.fast_forwarded_host, "{}", outcome.summary);
	assert_eq!(outcome.merged_branches, vec![second.branch]);
	assert!(crate_dir.join("later-batch.rs").is_file());
	assert_eq!(*calls.lock().expect("call log lock"), vec![None]);
	let backups = list_backup_refs(&layout).expect("backup refs");
	assert_eq!(backups.len(), 1, "{backups:?}");
	assert_eq!(backups[0].1, verified_sha);
	assert_eq!(load_entry(&crate_dir).phase, JournalPhase::Landed);
	let _ = fs::remove_dir_all(&repo_root);
}
