use super::*;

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
		let rel = "src/swarm/worktree.rs";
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
			path_in_scope(&host, &changed, &[normalize_task_scope_path("src/swarm")]),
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
		let rel = "src/swarm/worktree.rs";
		assert_eq!(normalize_task_scope_path(rel), rel);
		assert_eq!(normalize_task_scope_path(&format!("./{rel}")), rel);
		let scope = rel.to_string();
		assert!(path_in_scope(&host, rel, std::slice::from_ref(&scope)));
	})
	.await;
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
	assert!(
		err.to_string().contains("escapes workspace root"),
		"err={err}"
	);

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
