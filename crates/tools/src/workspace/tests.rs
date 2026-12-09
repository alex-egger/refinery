use super::*;
use refinery_base::paths::CanonicalizeExt;
use std::env;

#[test]
fn content_revision_is_fixed_width_stable_and_content_sensitive() {
	assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
	let a = content_revision("hello\nworld\n");
	assert_eq!(a.len(), 16);
	assert!(
		a.bytes()
			.all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
	);
	assert_eq!(a, content_revision("hello\nworld\n"));
	assert_ne!(a, content_revision("hello\nworld!"));
	assert_ne!(a, content_revision(""));
}

#[tokio::test]
async fn task_local_workspace_isolates_root_and_verification_state() {
	let tmp = env::temp_dir().join(format!(
		"loop_task_local_ws_{}_{}",
		std::process::id(),
		ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
	));
	fs::create_dir_all(tmp.join("src")).unwrap();
	fs::write(tmp.join("src/lib.rs"), "pub fn isolated() {}\n").unwrap();

	let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(tmp.clone());
	with_task_workspace(ctx, async {
		assert!(is_isolated_worktree());
		let resolved = resolve_workspace_path("src/lib.rs").unwrap();
		assert!(resolved.starts_with(tmp.canonicalize_plain().unwrap()));
		// Escaping back to the host workspace root from an isolated worktree is denied!
		let host_file = WORKSPACE_ROOT.join("Cargo.toml");
		assert!(resolve_workspace_path(host_file.to_str().unwrap()).is_err());

		active_verify_tracker().record_mutation("src/lib.rs");
		assert_eq!(active_verify_tracker().unverified_count(), 1);
	})
	.await;

	assert!(!is_isolated_worktree());
	let _ = fs::remove_dir_all(&tmp);
}
