use super::*;

#[tokio::test]
async fn host_head_move_skips_ff_without_stash_or_reset() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, candidate_sha) =
		candidate_with_file(&repo_root, &crate_dir, "headmove", "landed.rs");
	let branch = candidate.branch.clone();
	let verifier = host_mutating_verifier(repo_root.clone(), PathBuf::new(), true);

	let outcome = run_refinery_with_verifier(&crate_dir, &[candidate], false, &verifier)
		.await
		.expect("refinery run");
	assert!(!outcome.fast_forwarded_host);
	assert!(
		outcome.summary.contains("host HEAD moved"),
		"{}",
		outcome.summary
	);
	assert!(
		outcome
			.summary
			.contains("no host reset/stash was performed")
	);
	assert!(repo_root.join("host_move.rs").is_file());
	assert!(!crate_dir.join("landed.rs").exists());
	assert_eq!(
		run_git(&repo_root, &["stash", "list"]).expect("stash list"),
		""
	);
	assert_eq!(
		run_git(&repo_root, &["rev-parse", &branch]).expect("candidate branch survived"),
		candidate_sha
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn host_dirtied_during_verification_skips_ff_without_stash_or_reset() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let (candidate, candidate_sha) =
		candidate_with_file(&repo_root, &crate_dir, "latedirty", "landed.rs");
	let branch = candidate.branch.clone();
	let verifier =
		host_mutating_verifier(PathBuf::new(), crate_dir.join("late_dirty.txt"), false);

	let outcome = run_refinery_with_verifier(&crate_dir, &[candidate], false, &verifier)
		.await
		.expect("refinery run");
	assert!(!outcome.fast_forwarded_host);
	assert!(
		outcome.summary.contains("host working tree became dirty"),
		"{}",
		outcome.summary
	);
	assert!(outcome.summary.contains("late_dirty.txt"));
	assert!(
		outcome
			.summary
			.contains("no host reset/stash was performed")
	);
	assert!(crate_dir.join("late_dirty.txt").is_file());
	assert!(!crate_dir.join("landed.rs").exists());
	assert_eq!(
		run_git(&repo_root, &["stash", "list"]).expect("stash list"),
		""
	);
	assert_eq!(
		run_git(&repo_root, &["rev-parse", &branch]).expect("candidate branch survived"),
		candidate_sha
	);
	let _ = fs::remove_dir_all(&repo_root);
}
