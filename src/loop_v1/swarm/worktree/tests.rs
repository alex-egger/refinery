//! Unit tests for the Git worktree helpers.

use crate::loop_v1::build_info::SourceRevision;
use crate::loop_v1::paths::CanonicalizeExt;
use crate::loop_v1::tools::workspace::{SwarmTaskContext, with_task_workspace};
use std::{fs, path::Path};

use super::commit::{land_verified_host_patch_with_source_reader, plan_host_patch};
use super::naming::launch_instance_id;
use super::types::WorktreeCommitOutcome;
use super::{
	HOST_PATCH_VERIFIED_BADGE, HostPatchPlan, HostPatchVerification, TaskScope,
	acquire_host_write_lease, capture_host_baseline, commit_worktree_changes,
	create_task_worktree, diff_host_baseline, head_commit_sha, host_patch_checkpoint_eligible,
	is_host_write_lease_held, list_managed_worktrees, normalize_task_scope_path,
	path_in_scope, prepare_refinery_worktree, prune_managed_worktrees, remove_task_worktree,
	resolve_repo_layout, run_git, validate_host_patch_message,
};

// Preserved path used by Refinery/guard tests: worktree::tests::init_temp_git_repo.
pub(crate) use super::test_support::init_temp_git_repo;
fn land_verified_host_patch<F>(
	workspace_root: &Path,
	message: &str,
	verification: &HostPatchVerification,
	checkpoint: F,
) -> Result<super::types::HostPatchOutcome, String>
where
	F: FnOnce(&HostPatchPlan) -> Result<String, String>,
{
	let expected = SourceRevision::new("fnv1a64:test-only", 0);
	let injected = expected.clone();
	land_verified_host_patch_with_source_reader(
		workspace_root,
		message,
		verification,
		&expected,
		checkpoint,
		move |_| Some(injected.clone()),
	)
}

#[test]
fn worktree_lifecycle_supports_nested_monorepo_crate_and_excludes() {
	let (repo_root, crate_dir) = init_temp_git_repo(Some("crates/alpha"));

	let wt = create_task_worktree(&crate_dir, "42").expect("create worktree");
	assert!(wt.branch.starts_with("loop/task-42-"));
	assert!(wt.worktree_crate_root.ends_with("crates/alpha"));
	assert!(wt.worktree_crate_root.join("lib.rs").is_file());

	// Host git status must remain completely clean thanks to `.git/info/exclude`.
	let host_status = run_git(&repo_root, &["status", "--porcelain"]).unwrap();
	assert!(
		host_status.is_empty(),
		"unexpected host status: {host_status}"
	);

	// Modify inside the isolated worktree without touching host `lib.rs`.
	fs::write(
		wt.worktree_crate_root.join("lib.rs"),
		"pub fn hello() -> usize { 42 }\n",
	)
	.unwrap();
	assert_eq!(
		fs::read_to_string(crate_dir.join("lib.rs")).unwrap(),
		"pub fn hello() -> usize { 1 }\n"
	);

	let outcome =
		commit_worktree_changes(&wt, "loop(task-42): return 42").expect("commit worktree");
	match outcome {
		WorktreeCommitOutcome::Committed {
			branch,
			changed_files,
			..
		} => {
			assert_eq!(branch, wt.branch);
			assert_eq!(changed_files, vec!["crates/alpha/lib.rs".to_string()]);
		}
		WorktreeCommitOutcome::NoChanges => panic!("expected Committed"),
	}

	let listed = list_managed_worktrees(&crate_dir).unwrap();
	assert_eq!(listed.len(), 1);
	assert!(listed[0].branch.starts_with("loop/task-42-"));

	// Non-destructive cleanup only removes branches that are already merged into the host.
	run_git(&repo_root, &["merge", "--ff-only", &wt.branch])
		.expect("merge task branch into host");

	remove_task_worktree(&crate_dir, &wt.worktree_git_root, Some(&wt.branch), true).unwrap();
	assert!(list_managed_worktrees(&crate_dir).unwrap().is_empty());
	assert!(
		run_git(
			&repo_root,
			&[
				"rev-parse",
				"--verify",
				&format!("refs/heads/{}", wt.branch)
			],
		)
		.is_err(),
		"merged task branch should be deleted"
	);

	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn create_task_worktree_uses_launch_unique_names_for_each_call() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let launch_id = launch_instance_id();
	assert!(
		launch_id.contains(&std::process::id().to_string()),
		"launch id must identify this process: {launch_id}"
	);

	let first = create_task_worktree(&crate_dir, "42").expect("first worktree");
	let second = create_task_worktree(&crate_dir, "43").expect("second worktree");

	assert_eq!(first.branch, format!("loop/task-42-{launch_id}"));
	assert_eq!(second.branch, format!("loop/task-43-{launch_id}"));
	assert_ne!(first.branch, second.branch);
	assert_ne!(first.worktree_git_root, second.worktree_git_root);
	assert!(first.worktree_git_root.join(".git").exists());
	assert!(second.worktree_git_root.join(".git").exists());

	let listed = list_managed_worktrees(&crate_dir).expect("list worktrees");
	assert_eq!(listed.len(), 2);
	assert!(listed.iter().any(|wt| wt.branch == first.branch));
	assert!(listed.iter().any(|wt| wt.branch == second.branch));

	remove_task_worktree(
		&crate_dir,
		&first.worktree_git_root,
		Some(&first.branch),
		true,
	)
	.expect("remove first worktree");
	remove_task_worktree(
		&crate_dir,
		&second.worktree_git_root,
		Some(&second.branch),
		true,
	)
	.expect("remove second worktree");
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn create_task_worktree_refuses_existing_branch_without_resetting_it() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let slug = "42";
	let launch_id = launch_instance_id();
	let branch = format!("loop/task-{slug}-{launch_id}");
	run_git(&repo_root, &["branch", &branch]).expect("seed existing worker branch");
	let head_before = head_commit_sha(&repo_root).expect("head before");
	let expected_path = layout
		.worktrees_base
		.join(format!("task-{slug}-{launch_id}"));

	let err = create_task_worktree(&crate_dir, slug).expect_err("must refuse existing branch");
	assert!(
		err.contains("refusing to reset existing worker branch"),
		"{err}"
	);
	assert!(
		!expected_path.exists(),
		"failed create must not leave a worktree behind"
	);
	assert_eq!(head_commit_sha(&repo_root).unwrap(), head_before);
	assert_eq!(
		run_git(&repo_root, &["rev-parse", &branch]).unwrap(),
		head_before
	);
	assert!(list_managed_worktrees(&crate_dir).unwrap().is_empty());
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn create_task_worktree_refuses_existing_path_without_deleting_it() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let slug = "42";
	let launch_id = launch_instance_id();
	let occupied = layout
		.worktrees_base
		.join(format!("task-{slug}-{launch_id}"));
	fs::create_dir_all(&occupied).expect("seed occupied worker path");
	let sentinel = occupied.join("precious.txt");
	fs::write(&sentinel, "do not delete").expect("write sentinel");
	let head_before = head_commit_sha(&repo_root).expect("head before");

	let err = create_task_worktree(&crate_dir, slug).expect_err("must refuse occupied path");
	assert!(
		err.contains("refusing to remove existing worker path"),
		"{err}"
	);
	assert_eq!(fs::read_to_string(&sentinel).unwrap(), "do not delete");
	assert_eq!(head_commit_sha(&repo_root).unwrap(), head_before);
	let branch = format!("refs/heads/loop/task-{slug}-{launch_id}");
	assert!(run_git(&repo_root, &["rev-parse", "--verify", &branch]).is_err());
	let _ = fs::remove_dir_all(&repo_root);
}

// Regression for scope normalization in the layout this crate used to live in: a git
// root with the crate nested below it. Built on a fixture instead of the real repo --
// the real repo may be standalone, where the crate-relative prefix is empty and the
// interesting branch never runs.
#[tokio::test]
async fn task_scope_normalization_matches_path_in_scope_in_nested_monorepo() {
	let (repo_root, host) = init_temp_git_repo(Some("agent/refinery"));
	let host = host.canonicalize_plain().unwrap();
	let layout = resolve_repo_layout(&host).expect("fixture host must be in a git repo");
	let crate_rel = layout.crate_rel_path.to_string_lossy().replace('\\', "/");
	assert_eq!(crate_rel, "agent/refinery");

	let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(host.clone());
	with_task_workspace(ctx, async {
		let rel = "src/loop_v1/swarm/worktree.rs";
		let changed = format!("{crate_rel}/{rel}");
		let normalized = normalize_task_scope_path(rel);
		assert_eq!(normalized, rel, "user-facing scopes stay crate-relative");
		assert_eq!(normalize_task_scope_path(&changed), normalized);
		assert_eq!(normalize_task_scope_path(&format!("./{rel}")), normalized);
		assert_eq!(
			normalize_task_scope_path(&format!(".\\{}", rel.replace('/', "\\"))),
			normalized
		);

		assert!(
			path_in_scope(&host, &changed, std::slice::from_ref(&normalized)),
			"normalized scope must cover the repo-relative changed path"
		);
		assert!(path_in_scope(&host, rel, std::slice::from_ref(&normalized)));
		assert!(path_in_scope(
			&host,
			&changed,
			std::slice::from_ref(&changed)
		));
		assert!(
			path_in_scope(
				&host,
				&changed,
				&[normalize_task_scope_path("src/loop_v1/swarm")]
			),
			"directory scope covers nested files"
		);
		assert!(
			!path_in_scope(&host, &format!("{crate_rel}/src/other.rs"), &[normalized]),
			"unrelated paths stay out of scope"
		);
	})
	.await;
	let _ = fs::remove_dir_all(&repo_root);
}

#[tokio::test]
async fn task_scope_normalization_is_identity_in_standalone_repo() {
	let (repo_root, host) = init_temp_git_repo(None);
	let host = host.canonicalize_plain().unwrap();
	let layout = resolve_repo_layout(&host).expect("fixture host must be in a git repo");
	assert!(layout.crate_rel_path.as_os_str().is_empty());

	let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(host.clone());
	with_task_workspace(ctx, async {
		let rel = "src/loop_v1/swarm/worktree.rs";
		assert_eq!(normalize_task_scope_path(rel), rel);
		assert_eq!(normalize_task_scope_path(&format!("./{rel}")), rel);
		let scope = rel.to_string();
		assert!(path_in_scope(&host, rel, std::slice::from_ref(&scope)));
	})
	.await;
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn remove_task_worktree_preserves_dirty_worktree_and_reports_error() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let wt = create_task_worktree(&crate_dir, "dirty").expect("create worktree");
	let sentinel = wt.worktree_git_root.join("precious.txt");
	fs::write(&sentinel, "do not delete").expect("dirty the worktree");

	let err = remove_task_worktree(&crate_dir, &wt.worktree_git_root, Some(&wt.branch), true)
		.expect_err("dirty worktree must be preserved");
	assert!(err.contains("refusing to remove dirty worktree"), "{err}");
	assert_eq!(fs::read_to_string(&sentinel).unwrap(), "do not delete");
	assert!(wt.worktree_git_root.join(".git").exists());
	assert!(
		list_managed_worktrees(&crate_dir)
			.unwrap()
			.iter()
			.any(|entry| entry.branch == wt.branch),
		"dirty worktree must stay registered"
	);
	assert!(
		run_git(
			&repo_root,
			&[
				"rev-parse",
				"--verify",
				&format!("refs/heads/{}", wt.branch)
			],
		)
		.is_ok()
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn remove_task_worktree_preserves_unmerged_branch_and_reports_error() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let wt = create_task_worktree(&crate_dir, "unmerged").expect("create worktree");
	fs::write(
		wt.worktree_git_root.join("unmerged.rs"),
		"pub const UNMERGED: bool = true;\n",
	)
	.expect("write task change");
	commit_worktree_changes(&wt, "task change").expect("commit task change");

	let err = remove_task_worktree(&crate_dir, &wt.worktree_git_root, Some(&wt.branch), true)
		.expect_err("unmerged branch must be preserved");
	assert!(err.contains("refusing to delete unmerged branch"), "{err}");
	assert!(wt.worktree_git_root.join(".git").exists());
	assert!(
		run_git(
			&repo_root,
			&[
				"rev-parse",
				"--verify",
				&format!("refs/heads/{}", wt.branch)
			],
		)
		.is_ok()
	);

	// Once merged, the exact same non-destructive call is allowed to clean up.
	run_git(&repo_root, &["merge", "--ff-only", &wt.branch]).expect("fast-forward host");
	remove_task_worktree(&crate_dir, &wt.worktree_git_root, Some(&wt.branch), true)
		.expect("clean merged worktree should be removed");
	assert!(!wt.worktree_git_root.exists());
	assert!(
		run_git(
			&repo_root,
			&[
				"rev-parse",
				"--verify",
				&format!("refs/heads/{}", wt.branch)
			],
		)
		.is_err()
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn remove_task_worktree_reports_git_errors_without_discarding_the_worktree() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let wt = create_task_worktree(&crate_dir, "locked").expect("create worktree");
	let wt_str = wt.worktree_git_root.to_string_lossy().into_owned();
	run_git(&repo_root, &["worktree", "lock", &wt_str]).expect("lock worktree");

	let err = remove_task_worktree(&crate_dir, &wt.worktree_git_root, None, false)
		.expect_err("locked worktree removal must report the Git failure");
	assert!(err.contains("failed to remove worktree"), "{err}");
	assert!(wt.worktree_git_root.join(".git").exists());
	assert!(
		list_managed_worktrees(&crate_dir)
			.unwrap()
			.iter()
			.any(|entry| entry.branch == wt.branch),
		"locked worktree must stay registered"
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn force_prune_still_removes_dirty_worktree_and_unmerged_branch() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let wt = create_task_worktree(&crate_dir, "force").expect("create worktree");
	fs::write(wt.worktree_git_root.join("uncommitted.txt"), "discard me")
		.expect("dirty the worktree");

	let removed = prune_managed_worktrees(&crate_dir, true).expect("explicit force prune");
	assert_eq!(removed, 1);
	assert!(!wt.worktree_git_root.exists());
	assert!(
		run_git(
			&repo_root,
			&[
				"rev-parse",
				"--verify",
				&format!("refs/heads/{}", wt.branch)
			],
		)
		.is_err()
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn prepare_refinery_worktree_refuses_dirty_existing_worktree() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let target = head_commit_sha(&repo_root).expect("target sha");
	let (refinery_root, _) =
		prepare_refinery_worktree(&layout, &target).expect("prepare refinery worktree");
	let sentinel = refinery_root.join("dirty.txt");
	fs::write(&sentinel, "keep me").expect("dirty refinery worktree");

	let err = prepare_refinery_worktree(&layout, &target)
		.expect_err("dirty refinery worktree must be preserved");
	assert!(
		err.contains("refusing to reset dirty refinery worktree"),
		"{err}"
	);
	assert_eq!(fs::read_to_string(&sentinel).unwrap(), "keep me");
	assert_eq!(head_commit_sha(&refinery_root).unwrap(), target);
	assert!(
		run_git(
			&refinery_root,
			&["symbolic-ref", "--quiet", "--short", "HEAD"]
		)
		.expect("refinery branch")
			== "loop/refinery"
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn prepare_refinery_worktree_refuses_unexpected_directory() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let target = head_commit_sha(&repo_root).expect("target sha");
	let unexpected = layout.worktrees_base.join("_refinery");
	fs::create_dir_all(&unexpected).expect("seed unexpected directory");
	let sentinel = unexpected.join("precious.txt");
	fs::write(&sentinel, "do not delete").expect("write sentinel");

	let err = prepare_refinery_worktree(&layout, &target)
		.expect_err("unexpected directory must be preserved");
	assert!(
		err.contains("refusing to remove unexpected directory"),
		"{err}"
	);
	assert_eq!(fs::read_to_string(&sentinel).unwrap(), "do not delete");
	assert!(list_managed_worktrees(&crate_dir).unwrap().is_empty());
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn prepare_refinery_worktree_reuses_clean_worktree_for_a_new_target() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);
	let layout = resolve_repo_layout(&crate_dir).expect("repo layout");
	let first = head_commit_sha(&repo_root).expect("first target");
	let (refinery_root, _) =
		prepare_refinery_worktree(&layout, &first).expect("first refinery preparation");

	fs::write(
		repo_root.join("second.rs"),
		"pub const SECOND: bool = true;\n",
	)
	.expect("write host change");
	run_git(&repo_root, &["add", "-A"]).expect("stage host change");
	run_git(
		&repo_root,
		&[
			"-c",
			"user.name=test",
			"-c",
			"user.email=test@example.com",
			"commit",
			"--no-gpg-sign",
			"-m",
			"second",
		],
	)
	.expect("commit host change");
	let second = head_commit_sha(&repo_root).expect("second target");

	let (refinery_again, _) =
		prepare_refinery_worktree(&layout, &second).expect("second refinery preparation");
	assert_eq!(refinery_again, refinery_root);
	assert_eq!(head_commit_sha(&refinery_root).unwrap(), second);
	assert!(refinery_root.join("second.rs").is_file());
	assert!(
		run_git(&refinery_root, &["status", "--porcelain"])
			.expect("clean refinery status")
			.is_empty()
	);
	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn task_scope_exact_descendant_matching_and_legacy_unrestricted() {
	let (repo_root, _) = init_temp_git_repo(None);

	let unrestricted = TaskScope::unrestricted();
	assert!(unrestricted.is_unrestricted());
	assert!(unrestricted.allows_read_rel("src/lib.rs"));
	assert!(unrestricted.allows_write_rel("src/lib.rs"));
	assert!(unrestricted.allows_read_rel("."));
	assert!(unrestricted.allows_write_rel("."));

	let scoped = TaskScope::try_for_workspace(
		&repo_root,
		["./src/tools/delegate/**"],
		["src/swarm/types.rs", "docs/"],
	)
	.expect("normalize scope");
	assert_eq!(scoped.owns, vec!["src/tools/delegate"]);
	assert_eq!(scoped.reads, vec!["src/swarm/types.rs", "docs"]);

	// Exact & descendant write matches (and owns implies read access).
	assert!(scoped.allows_write(&repo_root, "src/tools/delegate"));
	assert!(scoped.allows_write(&repo_root, "src/tools/delegate/spec.rs"));
	assert!(scoped.allows_read(&repo_root, "src/tools/delegate/spec.rs"));

	// Exact & descendant read matches are readable, NOT writable.
	assert!(scoped.allows_read(&repo_root, "src/swarm/types.rs"));
	assert!(!scoped.allows_write(&repo_root, "src/swarm/types.rs"));
	assert!(scoped.allows_read(&repo_root, "docs/arch.md"));
	assert!(!scoped.allows_write(&repo_root, "docs/arch.md"));

	// Sibling prefix traps and parent paths are rejected.
	assert!(!scoped.allows_write(&repo_root, "src/tools/delegate.rs"));
	assert!(!scoped.allows_read(&repo_root, "src/tools/delegate.rs"));
	assert!(!scoped.allows_write(&repo_root, "src/tools/delegate_extra/x.rs"));
	assert!(!scoped.allows_read(&repo_root, "src/swarm/types.rs.bak"));
	assert!(!scoped.allows_read(&repo_root, "."));
	assert!(!scoped.allows_write(&repo_root, "src/tools"));

	// Escaping paths are rejected during construction.
	let err = TaskScope::try_for_workspace(&repo_root, ["../escape.rs"], Vec::<&str>::new())
		.expect_err("reject parent escape");
	assert!(err.contains("escapes workspace root"), "err={err}");

	// Off-scope file detection.
	let changed = vec![
		"src/tools/delegate/spec.rs".to_string(),
		"src/swarm/types.rs".to_string(),
	];
	assert_eq!(
		scoped.off_scope_files_rel(&changed),
		vec!["src/swarm/types.rs".to_string()]
	);
	assert!(unrestricted.off_scope_files_rel(&changed).is_empty());

	let _ = fs::remove_dir_all(&repo_root);
}

#[test]
fn task_scope_nested_containment_and_overlap_detection() {
	let parent = TaskScope::try_new(["src/a"], ["src/a", "src/b"]).expect("parent scope");
	let valid_child =
		TaskScope::try_new(["src/a/mod.rs"], ["src/b/read_only.rs"]).expect("valid child");
	assert!(parent.contains(&valid_child));
	assert!(parent.ensure_contains(&valid_child).is_ok());

	// Unrestricted child cannot widen a restricted parent.
	assert!(!parent.contains(&TaskScope::unrestricted()));
	assert!(parent.ensure_contains(&TaskScope::unrestricted()).is_err());

	// Read-only path in parent cannot be escalated to `owns` in child.
	let write_escalation =
		TaskScope::try_new(["src/b/read_only.rs"], ["src/b/read_only.rs"]).expect("child");
	assert!(!parent.contains(&write_escalation));

	// Out-of-bounds read in child is rejected.
	let read_escalation =
		TaskScope::try_new(["src/a/mod.rs"], ["src/c/secret_file.rs"]).expect("child");
	assert!(!parent.contains(&read_escalation));

	// Overlap detection: exact, ancestor, descendant, root vs disjoint siblings.
	let s_dir = TaskScope::try_new(["src/a"], Vec::<&str>::new()).unwrap();
	let s_sub = TaskScope::try_new(["src/a/nested/file.rs"], Vec::<&str>::new()).unwrap();
	let s_sib = TaskScope::try_new(["src/a_other"], Vec::<&str>::new()).unwrap();
	let s_f1 = TaskScope::try_new(["src/a/one.rs"], Vec::<&str>::new()).unwrap();
	let s_f2 = TaskScope::try_new(["src/a/two.rs"], Vec::<&str>::new()).unwrap();

	assert!(s_dir.overlaps_owns(&s_dir).is_some());
	assert!(s_dir.overlaps_owns(&s_sub).is_some());
	assert!(s_sub.overlaps_owns(&s_dir).is_some());
	assert!(s_dir.overlaps_owns(&s_sib).is_none());
	assert!(s_f1.overlaps_owns(&s_f2).is_none());
	assert!(s_dir.overlaps_owns(&TaskScope::unrestricted()).is_none());
}

#[test]
fn host_write_lease_exclusion_release_and_dirty_host_baseline_diff() {
	let (repo_root, _) = init_temp_git_repo(None);

	// Make the host dirty BEFORE acquiring the host write lease (must NOT require clean host).
	fs::create_dir_all(repo_root.join("src")).unwrap();
	fs::write(repo_root.join("src/lib.rs"), "pub fn dirty_baseline() {}\n").unwrap();
	fs::write(repo_root.join("preexisting_untracked.txt"), "keep me\n").unwrap();
	assert!(!super::status::is_host_tree_clean(&repo_root).unwrap());

	let lease1 = acquire_host_write_lease(&repo_root, 101, "polecat")
		.expect("acquire host write lease on dirty host");
	assert!(is_host_write_lease_held(&repo_root));

	// Second concurrent in-process lease must fail with actionable conflict error.
	let conflict = acquire_host_write_lease(&repo_root, 102, "polecat")
		.expect_err("second host writer must fail");
	assert!(conflict.contains("#101"), "conflict={conflict}");
	assert!(conflict.contains("worktree"), "conflict={conflict}");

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
			ext_conflict.contains("another process holds exclusive host checkout write lock"),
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

// ── Root-only host patch landing core tests (temporary repos only) ───────────

fn verified_boundary() -> HostPatchVerification {
	HostPatchVerification::from_verifier_output(&format!(
		"cargo verify: ok (fmt ✓ · check ✓ · test ✓) {HOST_PATCH_VERIFIED_BADGE}"
	))
	.expect("full verification marker")
}

fn test_checkpoint(_plan: &HostPatchPlan) -> Result<String, String> {
	Ok("test-host-patch-checkpoint".to_string())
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
	assert!(err.contains("pre-staged overlap"), "{err}");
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
	assert!(err.contains("no changes"), "{err}");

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
	assert!(err.contains("single line"), "{err}");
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
	assert!(err.contains("attached HEAD"), "{err}");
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
	assert!(err.contains("secret/suspect"), "{err}");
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
		assert!(err.contains("symlink"), "{err}");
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
	assert!(err.contains("HEAD moved"), "{err}");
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
	assert!(err.contains("state changed"), "{err}");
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
	assert!(err.contains("still dirty"), "{err}");
	assert!(err.contains("treating as failure"), "{err}");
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
	super::git::run_git(&repo_root, &["add", "-A", "--", "."]).unwrap();
	super::git::run_git(&repo_root, &["commit", "-m", "seed package"]).unwrap();
	let head_before = head_commit_sha(&repo_root).unwrap();
	fs::write(crate_dir.join("src/lib.rs"), "pub fn verified() {}\n").unwrap();
	let expected = crate::loop_v1::build_info::source_revision_at(&crate_dir).unwrap();
	let err = super::commit::land_verified_host_patch(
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
	assert!(err.contains("source drift"), "{err}");
	assert_eq!(head_commit_sha(&repo_root).unwrap(), head_before);
	let _ = fs::remove_dir_all(&repo_root);
}
