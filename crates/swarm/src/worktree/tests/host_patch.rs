use super::*;

#[test]
fn host_write_lease_exclusion_release_and_dirty_host_baseline_diff() {
	let (repo_root, _) = init_temp_git_repo(None);

	// Make the host dirty BEFORE acquiring the host write lease (must NOT require clean host).
	fs::create_dir_all(repo_root.join("src")).unwrap();
	fs::write(repo_root.join("src/lib.rs"), "pub fn dirty_baseline() {}\n").unwrap();
	fs::write(repo_root.join("preexisting_untracked.txt"), "keep me\n").unwrap();
	assert!(!super::super::status::is_host_tree_clean(&repo_root).unwrap());

	let lease1 = acquire_host_write_lease(&repo_root, 101, "polecat")
		.expect("acquire host write lease on dirty host");
	assert!(is_host_write_lease_held(&repo_root));

	// Second concurrent in-process lease must fail with actionable conflict error.
	let conflict = acquire_host_write_lease(&repo_root, 102, "polecat")
		.expect_err("second host writer must fail");
	assert!(conflict.to_string().contains("#101"), "conflict={conflict}");
	assert!(
		conflict.to_string().contains("worktree"),
		"conflict={conflict}"
	);

	// Baseline snapshot attributes only post-baseline edits to the host worker.
	let baseline = capture_host_baseline(&repo_root).expect("capture dirty host baseline");
	fs::write(repo_root.join("src/worker_edit.rs"), "pub fn added() {}\n").unwrap();
	let diff = diff_host_baseline(&repo_root, Some(&baseline)).expect("diff host baseline");
	assert_eq!(diff.changed_files, vec!["src/worker_edit.rs".to_string()]);
	assert!(!diff.base_revision.is_empty());
	assert_eq!(
		Some(diff.base_revision.as_str()),
		diff.head_revision.as_deref()
	);

	// Dropping lease1 immediately releases both in-process state and lock file.
	drop(lease1);
	assert!(!is_host_write_lease_held(&repo_root));

	// Simulate an external OS process holding `<git_common_dir>/loop-host-write.lock`.
	let layout = resolve_repo_layout(&repo_root).unwrap();
	let lock_path = layout.git_common_dir.join("loop-host-write.lock");
	let ext_file = fs::OpenOptions::new()
		.read(true)
		.write(true)
		.create(true)
		.truncate(false)
		.open(&lock_path)
		.unwrap();
	if ext_file.try_lock().is_ok() {
		let ext_conflict = acquire_host_write_lease(&repo_root, 103, "polecat")
			.expect_err("cross-process file lock must block");
		assert!(
			ext_conflict
				.to_string()
				.contains("another process holds exclusive host checkout write lock"),
			"ext_conflict={ext_conflict}"
		);
		let _ = ext_file.unlock();
	}
	drop(ext_file);

	let lease2 = acquire_host_write_lease(&repo_root, 104, "polecat")
		.expect("reacquire after external lock release");
	drop(lease2);
	assert!(!is_host_write_lease_held(&repo_root));

	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn host_patch_lands_nested_tracked_untracked_and_deleted_files() {
	let (repo_root, crate_dir) = init_temp_git_repo(Some("crates/alpha"));
	let deleted = crate_dir.join("deleted.rs");
	fs::write(&deleted, "pub const OLD: u8 = 1;\n").unwrap();
	run_git(&repo_root, &["add", "-A"]).unwrap();
	run_git(
		&repo_root,
		&["commit", "--no-gpg-sign", "-m", "seed deleted file"],
	)
	.unwrap();
	let head_before = head_commit_sha(&repo_root).unwrap();

	fs::create_dir_all(crate_dir.join("nested")).unwrap();
	fs::write(
		crate_dir.join("nested/added.rs"),
		"pub const NEW: u8 = 2;\n",
	)
	.unwrap();
	fs::write(crate_dir.join("lib.rs"), "pub fn hello() -> usize { 42 }\n").unwrap();
	fs::remove_file(&deleted).unwrap();

	let plan = plan_host_patch(&crate_dir).expect("host patch plan");
	assert_eq!(plan.branch, "main");
	assert_eq!(plan.head, head_before);
	assert!(plan.dirty.iter().any(|path| path == "nested/added.rs"));
	assert!(host_patch_checkpoint_eligible(
		&crate_dir,
		"nested/added.rs"
	));
	assert!(!host_patch_checkpoint_eligible(&crate_dir, "deleted.rs"));

	let outcome = land_verified_host_patch(
		&crate_dir,
		"loop: land nested patch",
		&verified_boundary(),
		test_checkpoint,
	)
	.expect("land verified host patch");
	assert_eq!(outcome.branch, "main");
	assert_eq!(outcome.checkpoint_name, "test-host-patch-checkpoint");
	assert_eq!(outcome.verified_badge, HOST_PATCH_VERIFIED_BADGE);
	assert_eq!(outcome.changed_file_count, 3);
	assert_eq!(
		outcome.changed_files,
		vec!["deleted.rs", "lib.rs", "nested/added.rs"]
	);
	assert!(outcome.diff_stat.contains("nested/added.rs"));
	assert_ne!(outcome.commit_sha, head_before);

	let status = run_git(
		&crate_dir,
		&["status", "--porcelain", "--untracked-files=all", "--", "."],
	)
	.unwrap();
	assert!(status.is_empty(), "workspace status after commit: {status}");
	let committed = run_git(
		&repo_root,
		&["show", "--pretty=format:", "--name-only", "HEAD"],
	)
	.unwrap();
	assert!(committed.contains("crates/alpha/nested/added.rs"));
	assert!(committed.contains("crates/alpha/deleted.rs"));

	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn host_patch_preserves_unrelated_staged_sibling_and_refuses_workspace_overlap() {
	let (repo_root, crate_dir) = init_temp_git_repo(Some("crates/alpha"));
	let sibling_dir = repo_root.join("crates/beta");
	fs::create_dir_all(&sibling_dir).unwrap();
	fs::write(sibling_dir.join("lib.rs"), "pub fn beta() {}\n").unwrap();
	run_git(&repo_root, &["add", "-A"]).unwrap();
	run_git(
		&repo_root,
		&["commit", "--no-gpg-sign", "-m", "seed sibling"],
	)
	.unwrap();

	fs::write(sibling_dir.join("lib.rs"), "pub fn beta_staged() {}\n").unwrap();
	run_git(&repo_root, &["add", "--", "crates/beta/lib.rs"]).unwrap();
	assert_eq!(
		run_git(&repo_root, &["diff", "--cached", "--name-only"]).unwrap(),
		"crates/beta/lib.rs"
	);
	fs::write(crate_dir.join("lib.rs"), "pub fn alpha() {}\n").unwrap();

	let outcome = land_verified_host_patch(
		&crate_dir,
		"loop: land alpha only",
		&verified_boundary(),
		test_checkpoint,
	)
	.expect("land with staged sibling");
	assert_eq!(outcome.changed_files, vec!["lib.rs"]);
	assert_eq!(
		run_git(&repo_root, &["diff", "--cached", "--name-only"]).unwrap(),
		"crates/beta/lib.rs"
	);
	assert_eq!(
		run_git(&repo_root, &["status", "--porcelain", "--", "crates/beta"]).unwrap(),
		"M  crates/beta/lib.rs"
	);
	assert!(
		run_git(&repo_root, &["show", ":crates/beta/lib.rs"])
			.unwrap()
			.contains("beta_staged")
	);
	let committed = run_git(
		&repo_root,
		&["show", "--pretty=format:", "--name-only", "HEAD"],
	)
	.unwrap();
	assert!(!committed.contains("crates/beta"), "{committed}");

	// Pre-staged changes inside the workspace are an unsafe overlap: refuse without committing.
	fs::write(crate_dir.join("lib.rs"), "pub fn alpha_staged() {}\n").unwrap();
	run_git(&repo_root, &["add", "--", "crates/alpha/lib.rs"]).unwrap();
	fs::write(crate_dir.join("lib.rs"), "pub fn alpha_unstaged() {}\n").unwrap();
	let head_before_refusal = head_commit_sha(&repo_root).unwrap();
	let err = land_verified_host_patch(
		&crate_dir,
		"loop: unsafe overlap",
		&verified_boundary(),
		|_plan| panic!("checkpoint must not run for pre-staged overlap"),
	)
	.expect_err("refuse pre-staged overlap");
	assert!(err.to_string().contains("pre-staged overlap"), "{err}");
	assert_eq!(head_commit_sha(&repo_root).unwrap(), head_before_refusal);
	assert_eq!(
		run_git(&repo_root, &["diff", "--cached", "--name-only"]).unwrap(),
		"crates/alpha/lib.rs\ncrates/beta/lib.rs"
	);

	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn host_patch_refuses_empty_patch_and_bad_messages() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let head_before = head_commit_sha(&repo_root).unwrap();
	let err =
		land_verified_host_patch(&crate_dir, "loop: nothing", &verified_boundary(), |_plan| {
			panic!("checkpoint must not run for an empty patch")
		})
		.expect_err("refuse empty patch");
	assert!(err.to_string().contains("no changes"), "{err}");

	assert!(validate_host_patch_message("").is_err());
	assert!(validate_host_patch_message("one\ntwo").is_err());
	assert!(validate_host_patch_message("tab\there").is_err());
	assert!(validate_host_patch_message(&"x".repeat(201)).is_err());
	assert_eq!(
		validate_host_patch_message("  loop: trimmed  ").unwrap(),
		"loop: trimmed"
	);

	fs::write(crate_dir.join("lib.rs"), "pub fn hello() -> usize { 7 }\n").unwrap();
	let err =
		land_verified_host_patch(&crate_dir, "multi\nline", &verified_boundary(), |_plan| {
			panic!("checkpoint must not run for a bad message")
		})
		.expect_err("refuse multiline message");
	assert!(err.to_string().contains("single line"), "{err}");
	assert_eq!(head_commit_sha(&repo_root).unwrap(), head_before);

	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn host_patch_refuses_detached_head() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	fs::write(crate_dir.join("lib.rs"), "pub fn hello() -> usize { 9 }\n").unwrap();
	run_git(&repo_root, &["checkout", "--detach", "HEAD"]).unwrap();
	let head_before = head_commit_sha(&repo_root).unwrap();

	let err = land_verified_host_patch(
		&crate_dir,
		"loop: detached",
		&verified_boundary(),
		|_plan| panic!("checkpoint must not run on detached HEAD"),
	)
	.expect_err("refuse detached HEAD");
	assert!(err.to_string().contains("attached HEAD"), "{err}");
	assert_eq!(head_commit_sha(&repo_root).unwrap(), head_before);
	assert!(
		run_git(&repo_root, &["status", "--porcelain"])
			.unwrap()
			.contains("lib.rs")
	);

	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn host_patch_refuses_secret_and_symlink_dirty_paths() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let head_before = head_commit_sha(&repo_root).unwrap();
	fs::write(crate_dir.join(".env"), "SECRET=1\n").unwrap();
	let err =
		land_verified_host_patch(&crate_dir, "loop: secret", &verified_boundary(), |_plan| {
			panic!("checkpoint must not run for secret paths")
		})
		.expect_err("refuse secret path");
	assert!(err.to_string().contains("secret/suspect"), "{err}");
	fs::remove_file(crate_dir.join(".env")).unwrap();

	#[cfg(unix)]
	{
		std::os::unix::fs::symlink(crate_dir.join("lib.rs"), crate_dir.join("link.rs"))
			.unwrap();
		let err = land_verified_host_patch(
			&crate_dir,
			"loop: symlink",
			&verified_boundary(),
			|_plan| panic!("checkpoint must not run for symlink paths"),
		)
		.expect_err("refuse symlink path");
		assert!(err.to_string().contains("symlink"), "{err}");
	}

	assert_eq!(head_commit_sha(&repo_root).unwrap(), head_before);
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn host_patch_requires_full_verification_marker() {
	assert!(
		HostPatchVerification::from_verifier_output("cargo verify (targeted `host`) ok")
			.is_err()
	);
	assert!(
		HostPatchVerification::from_verifier_output(&format!(
			"cargo verify: ok (fmt ✓ · check ✓ · test ✓) {HOST_PATCH_VERIFIED_BADGE}"
		))
		.is_ok()
	);
}

#[test]
fn host_patch_refuses_head_movement_and_dirty_race_before_commit() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	fs::write(crate_dir.join("lib.rs"), "pub fn hello() -> usize { 11 }\n").unwrap();
	let head_before = head_commit_sha(&repo_root).unwrap();
	let repo_for_race = repo_root.clone();
	let err = land_verified_host_patch(
		&crate_dir,
		"loop: head race",
		&verified_boundary(),
		|_plan| {
			run_git(
				&repo_for_race,
				&["commit", "--allow-empty", "--no-gpg-sign", "-m", "race"],
			)?;
			Ok("race-checkpoint".to_string())
		},
	)
	.expect_err("refuse HEAD race");
	assert!(err.to_string().contains("HEAD moved"), "{err}");
	assert_ne!(head_commit_sha(&repo_root).unwrap(), head_before);
	assert!(
		run_git(&repo_root, &["status", "--porcelain"])
			.unwrap()
			.contains("lib.rs")
	);

	let _ = fs::remove_dir_all(&repo_root);

	let (repo_root, crate_dir) = init_temp_git_repo(None);
	fs::write(crate_dir.join("lib.rs"), "pub fn hello() -> usize { 12 }\n").unwrap();
	let head_before = head_commit_sha(&repo_root).unwrap();
	let err = land_verified_host_patch(
		&crate_dir,
		"loop: dirty race",
		&verified_boundary(),
		|plan| {
			fs::write(
				plan.workspace_root.join("late.rs"),
				"pub const LATE: u8 = 1;\n",
			)
			.unwrap();
			Ok("dirty-race-checkpoint".to_string())
		},
	)
	.expect_err("refuse dirty state race");
	assert!(err.to_string().contains("state changed"), "{err}");
	assert_eq!(head_commit_sha(&repo_root).unwrap(), head_before);

	let _ = fs::remove_dir_all(&repo_root);
}

#[cfg(unix)]
#[test]
fn host_patch_reports_postcommit_postcondition_failure_honestly() {
	use std::os::unix::fs::PermissionsExt;

	let (repo_root, crate_dir) = init_temp_git_repo(None);
	fs::write(crate_dir.join("lib.rs"), "pub fn hello() -> usize { 13 }\n").unwrap();
	let head_before = head_commit_sha(&repo_root).unwrap();
	let hook = repo_root.join(".git/hooks/post-commit");
	fs::write(
		&hook,
		format!(
			"#!/bin/sh\nprintf 'dirty\\n' > '{}'\n",
			crate_dir.join("after_commit.rs").display()
		),
	)
	.unwrap();
	fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();

	let err = land_verified_host_patch(
		&crate_dir,
		"loop: postcondition failure",
		&verified_boundary(),
		test_checkpoint,
	)
	.expect_err("postcondition must be reported as failure");
	assert!(err.to_string().contains("still dirty"), "{err}");
	assert!(err.to_string().contains("treating as failure"), "{err}");
	assert_ne!(head_commit_sha(&repo_root).unwrap(), head_before);
	assert!(crate_dir.join("after_commit.rs").is_file());

	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn landing_rejects_real_source_fingerprint_drift_before_commit() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	fs::create_dir_all(crate_dir.join("src")).unwrap();
	fs::write(
		crate_dir.join("Cargo.toml"),
		"[package]\nname = \"drift\"\nversion = \"0.1.0\"\n",
	)
	.unwrap();
	fs::create_dir_all(crate_dir.join("crates/base")).unwrap();
	fs::write(crate_dir.join("crates/base/build.rs"), "fn main() {}\n").unwrap();
	fs::write(crate_dir.join("src/lib.rs"), "pub fn seed() {}\n").unwrap();
	super::super::git::run_git(&repo_root, &["add", "-A", "--", "."]).unwrap();
	super::super::git::run_git(&repo_root, &["commit", "-m", "seed package"]).unwrap();
	let head_before = head_commit_sha(&repo_root).unwrap();
	fs::write(crate_dir.join("src/lib.rs"), "pub fn verified() {}\n").unwrap();
	let expected = refinery_base::build_info::source_revision_at(&crate_dir).unwrap();
	let err = super::super::commit::land_verified_host_patch(
		&crate_dir,
		"loop: reject drift",
		&verified_boundary(),
		&expected,
		|plan| {
			fs::write(
				plan.workspace_root.join("src/lib.rs"),
				"pub fn drifted() {}\n",
			)
			.unwrap();
			test_checkpoint(plan)
		},
	)
	.expect_err("source drift must refuse the commit");
	assert!(err.to_string().contains("source drift"), "{err}");
	assert_eq!(head_commit_sha(&repo_root).unwrap(), head_before);
	let _ = fs::remove_dir_all(&repo_root);
}
