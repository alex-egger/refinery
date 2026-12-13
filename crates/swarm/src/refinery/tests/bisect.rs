use super::*;
use refinery_base::Error;

#[tokio::test]
async fn refinery_bisects_failing_branch_and_lands_all_healthy_branches() {
	let (repo_root, crate_dir) = init_temp_git_repo(None);

	let make_branch = |slug: &str, file: &str, content: &str| {
		let wt = create_task_worktree(&crate_dir, slug).unwrap();
		fs::write(wt.worktree_crate_root.join(file), content).unwrap();
		commit_worktree_changes(&wt, &format!("task {slug}")).unwrap();
		RefineryCandidate {
			label: slug.to_string(),
			branch: wt.branch,
			worktree_git_root: Some(wt.worktree_git_root),
			acceptance_filter: None,
		}
	};

	let c1 = make_branch("1", "a.rs", "pub const A: usize = 1;\n");
	let c2_bad = make_branch("2", "bad.rs", "BROKEN_COMPILE_ERROR\n");
	let c3 = make_branch("3", "b.rs", "pub const B: usize = 2;\n");
	let c4 = make_branch("4", "c.rs", "pub const C: usize = 3;\n");

	fn verifier<'a>(
		crate_root: &'a Path,
		_filter: Option<&'a str>,
	) -> Pin<Box<dyn Future<Output = Result<(), Error>> + Send + 'a>> {
		let bad_exists = crate_root.join("bad.rs").exists();
		Box::pin(async move {
			if bad_exists {
				Err("error[E0425]: broken syntax in bad.rs:1#aa".into())
			} else {
				Ok(())
			}
		})
	}
	let expected_ok = vec![c1.branch.clone(), c3.branch.clone(), c4.branch.clone()];
	let expected_bad = c2_bad.branch.clone();

	let outcome =
		run_refinery_with_verifier(&crate_dir, &[c1, c2_bad, c3, c4], true, &verifier)
			.await
			.expect("refinery run");

	assert!(outcome.fast_forwarded_host);
	assert_eq!(outcome.merged_branches, expected_ok);
	assert_eq!(outcome.failed_branches.len(), 1);
	assert_eq!(outcome.failed_branches[0].0, expected_bad);
	assert!(crate_dir.join("a.rs").is_file());
	assert!(crate_dir.join("b.rs").is_file());
	assert!(crate_dir.join("c.rs").is_file());
	assert!(!crate_dir.join("bad.rs").exists());

	let _ = fs::remove_dir_all(&repo_root);
}
