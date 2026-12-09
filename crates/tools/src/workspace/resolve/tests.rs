use super::*;

#[test]
fn workspace_sandbox_rejects_parent_escape_and_allows_nested_targets() {
	assert!(resolve_workspace_path("../../../../etc/passwd").is_err());
	let inside = resolve_workspace_path("src/nonexistent_dir/new_file.rs").unwrap();
	assert!(inside.starts_with(&*WORKSPACE_ROOT));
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
