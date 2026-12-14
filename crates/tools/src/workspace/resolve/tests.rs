use super::*;

#[test]
fn workspace_sandbox_rejects_parent_escape_and_allows_nested_targets() {
	assert!(resolve_workspace_path("../../../../etc/passwd").is_err());
	let inside = resolve_workspace_path("src/nonexistent_dir/new_file.rs").unwrap();
	assert!(inside.starts_with(&*WORKSPACE_ROOT));
}

/// The home directory and the workspace's absolute path must not appear in a refusal: a model
/// that was led here by a page learns from them who and where the user is.
fn assert_no_host_path_in(refusal: &str, given: &str, boundary: &str) {
	let home = std::env::var("HOME").unwrap_or_default();
	assert!(
		refusal.contains(given),
		"the refusal does not name the path as it was given: {refusal}"
	);
	assert!(
		refusal.contains(boundary),
		"the refusal does not name the boundary it crossed: {refusal}"
	);
	let root = WORKSPACE_ROOT.display().to_string();
	assert!(
		!refusal.contains(&root),
		"the refusal leaks the workspace's absolute path: {refusal}"
	);
	if !home.is_empty() {
		assert!(
			!refusal.contains(&home),
			"the refusal leaks the home directory: {refusal}"
		);
	}
}

#[test]
fn a_root_refusal_says_outside_the_workspace_and_names_no_host_path() {
	for given in ["/etc/passwd", "../outside.txt"] {
		let refusal = resolve_workspace_path(given).err().unwrap().to_string();
		assert_no_host_path_in(&refusal, given, "outside the workspace");
	}
}

#[tokio::test]
async fn a_workers_refusal_says_outside_the_worktree_and_names_no_host_path() {
	let nanos = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.unwrap()
		.as_nanos();
	let worktree =
		std::env::temp_dir().join(format!("loop_refusal_{}_{nanos}", std::process::id()));
	fs::create_dir_all(&worktree).unwrap();
	let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(worktree.clone());
	with_task_workspace(ctx, async {
		for given in ["/etc/passwd", "../outside.txt"] {
			let refusal = resolve_workspace_path(given).err().unwrap().to_string();
			assert_no_host_path_in(&refusal, given, "outside the task's worktree");
			assert!(
				!refusal.contains(&worktree.display().to_string()),
				"the refusal leaks the worktree's absolute path: {refusal}"
			);
		}
	})
	.await;
	let _ = fs::remove_dir_all(&worktree);
}

#[test]
fn secret_guard_blocks_credentials_and_allows_templates() {
	assert!(is_secret_path(Path::new(".env")));
	assert!(is_secret_path(Path::new(".env.toml")));
	assert!(is_secret_path(Path::new(".env.production")));
	assert!(is_secret_path(Path::new("keys/server.pem")));
	assert!(is_secret_path(Path::new("id_ed25519")));
	assert!(is_secret_path(Path::new(".npmrc")));

	assert!(!is_secret_path(Path::new(".env.example")));
	assert!(!is_secret_path(Path::new(".env.toml.example")));
	assert!(!is_secret_path(Path::new(".env.sample")));
	assert!(!is_secret_path(Path::new("src/dotenv.rs")));

	assert!(resolve_workspace_path(".env.toml").is_err());
	assert!(resolve_workspace_path(".env").is_err());
}

#[test]
fn secret_guard_blocks_the_credential_names_the_list_missed() {
	// `.envrc` exports what the environment holds, a bare `credentials` and
	// `.git-credentials` hold what their name says, and `_netrc` is `_netrc` however it is
	// spelled.
	assert!(is_secret_path(Path::new(".envrc")));
	assert!(is_secret_path(Path::new("credentials")));
	assert!(is_secret_path(Path::new(".git-credentials")));
	assert!(is_secret_path(Path::new("_netrc")));

	// The bare names are exact: a document beside one stays readable.
	assert!(!is_secret_path(Path::new("credentials.md")));
	assert!(!is_secret_path(Path::new("netrc.md")));
	assert!(!is_secret_path(Path::new("my_credentials")));
}

#[tokio::test]
async fn task_scope_enforces_read_and_write_denial_across_workspace_tools() {
	use crate::checkpoint::CheckpointWorkspace;
	use crate::fs_read::ReadFile;
	use crate::fs_write::{
		PatchLines, append_file, create_directory, delete_file, move_file, write_file,
	};
	use crate::refactor::RefactorRename;
	use rig::tool::Tool;
	use serde_json::json;
	use std::time::{SystemTime, UNIX_EPOCH};

	async fn call_tool<T: Tool>(
		tool: T,
		args: serde_json::Value,
	) -> Result<T::Output, T::Error>
	where
		T::Args: serde::de::DeserializeOwned,
	{
		let parsed: T::Args = serde_json::from_value(args).expect("valid tool args");
		let mut tool_ctx = rig::tool::ToolContext::new();
		tool.call(&mut tool_ctx, parsed).await
	}
	let nanos = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.expect("clock")
		.as_nanos();
	let temp_root =
		std::env::temp_dir().join(format!("loop-scope-tools-{}-{nanos}", std::process::id()));
	fs::create_dir_all(temp_root.join("owned")).expect("create owned");
	fs::create_dir_all(temp_root.join("readonly")).expect("create readonly");
	fs::create_dir_all(temp_root.join("forbidden")).expect("create forbidden");

	fs::write(
		temp_root.join("owned/lib.rs"),
		"pub fn alpha_val() -> i32 {\n\t1\n}\n",
	)
	.expect("seed owned");
	fs::write(
		temp_root.join("readonly/util.rs"),
		"pub fn alpha_val() -> i32 {\n\t2\n}\n",
	)
	.expect("seed readonly");
	fs::write(
		temp_root.join("forbidden/secret_mod.rs"),
		"pub fn hidden() {}\n",
	)
	.expect("seed forbidden");

	let canonical_root = temp_root.canonicalize_plain().expect("canonical temp root");
	let scope = TaskScope::try_for_workspace(
		&canonical_root,
		["owned/**"],
		["owned", "readonly/util.rs"],
	)
	.expect("valid scope");

	let mut ctx = SwarmTaskContext::new_root(1, 4).with_scope(scope);
	ctx.root = canonical_root.clone();

	with_task_workspace(ctx, async {
		// Read boundary: owned and explicit reads allowed; forbidden & workspace root denied.
		assert!(resolve_workspace_path("owned/lib.rs").is_ok());
		assert!(resolve_workspace_path("readonly/util.rs").is_ok());
		assert!(resolve_workspace_path("forbidden/secret_mod.rs").is_err());
		assert!(resolve_workspace_path(".").is_err());

		assert!(
			call_tool(ReadFile, json!({ "file": "readonly/util.rs" }))
				.await
				.is_ok()
		);
		assert!(
			call_tool(ReadFile, json!({ "file": "forbidden/secret_mod.rs" }))
				.await
				.is_err()
		);

		// Write boundary: fs_write primitives allow `owned` and deny `readonly` + `forbidden`.
		assert!(write_file("owned/extra.txt".into(), "hello\n".into()).is_ok());
		assert!(
			append_file(
				"owned/extra.txt".into(),
				"world\n".into(),
				Some(true),
				Some(true)
			)
			.is_ok()
		);
		assert!(create_directory("owned/subdir".into()).is_ok());
		assert!(
			move_file(
				"owned/extra.txt".into(),
				"owned/subdir/moved.txt".into(),
				Some(false)
			)
			.is_ok()
		);
		assert!(delete_file("owned/subdir/moved.txt".into(), Some(false)).is_ok());

		assert!(write_file("readonly/util.rs".into(), "// nope\n".into()).is_err());
		assert!(
			append_file(
				"readonly/util.rs".into(),
				"// nope\n".into(),
				Some(true),
				Some(true)
			)
			.is_err()
		);
		assert!(create_directory("readonly/sub".into()).is_err());
		assert!(delete_file("readonly/util.rs".into(), Some(false)).is_err());
		assert!(
			move_file(
				"owned/lib.rs".into(),
				"readonly/moved.rs".into(),
				Some(true)
			)
			.is_err()
		);
		assert!(
			move_file(
				"readonly/util.rs".into(),
				"owned/stolen.rs".into(),
				Some(true)
			)
			.is_err()
		);

		// patch_lines denies readonly, allows owned.
		assert!(
			call_tool(
				PatchLines,
				json!({
					"file": "readonly/util.rs",
					"edits": [{ "op": "append", "replacement": "// nope" }]
				}),
			)
			.await
			.is_err()
		);
		assert!(
			call_tool(
				PatchLines,
				json!({
					"file": "owned/lib.rs",
					"edits": [{ "op": "append", "replacement": "pub fn extra_fn() -> i32 { 3 }" }]
				}),
			)
			.await
			.is_ok()
		);

		// refactor_rename denies readonly target and succeeds inside owned.
		assert!(
			call_tool(
				RefactorRename,
				json!({ "find": "util_val", "replace": "hacked", "path": "readonly/util.rs" }),
			)
			.await
			.is_err()
		);
		assert!(
			call_tool(
				RefactorRename,
				json!({ "find": "extra_fn", "replace": "owned_renamed", "path": "owned" }),
			)
			.await
			.is_ok()
		);

		// checkpoint_workspace scopes full save/restore to owned without touching readonly/forbidden.
		assert!(
			call_tool(
				CheckpointWorkspace,
				json!({ "action": "save", "name": "ro", "files": ["readonly/util.rs"] }),
			)
			.await
			.is_err()
		);
		call_tool(
			CheckpointWorkspace,
			json!({ "action": "save", "name": "scoped" }),
		)
		.await
		.expect("scoped save");
		write_file("owned/lib.rs".into(), "corrupted\n".into()).unwrap();
		write_file("owned/extra.txt".into(), "temp\n".into()).unwrap();
		call_tool(
			CheckpointWorkspace,
			json!({ "action": "restore", "name": "scoped" }),
		)
		.await
		.expect("scoped restore");
		assert!(
			fs::read_to_string(canonical_root.join("owned/lib.rs"))
				.unwrap()
				.contains("owned_renamed")
		);
		assert!(!canonical_root.join("owned/extra.txt").exists());
		assert!(canonical_root.join("readonly/util.rs").exists());
		assert!(canonical_root.join("forbidden/secret_mod.rs").exists());
	})
	.await;

	let _ = fs::remove_dir_all(&canonical_root);
}
