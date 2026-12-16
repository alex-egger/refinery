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

	// Every name an env file is read under is kept from the tools, and its templates are not.
	for name in refinery_base::dotenv::env_file_names() {
		assert!(is_secret_path(Path::new(name)), "{name}");
		assert!(
			is_secret_path(Path::new(&format!("config/{name}"))),
			"{name}"
		);
		assert!(
			is_secret_path(Path::new(&name.to_ascii_uppercase())),
			"{name}"
		);
		for suffix in [".example", ".sample", ".template"] {
			assert!(
				!is_secret_path(Path::new(&format!("{name}{suffix}"))),
				"{name}{suffix}"
			);
		}
		assert!(resolve_workspace_path(name).is_err(), "{name}");
	}
	// A name that merely holds one of them is something else's.
	assert!(!is_secret_path(Path::new("my_env.toml")));
	assert!(!is_secret_path(Path::new("environment.md")));
	assert!(!is_secret_path(Path::new("env.txt")));
	assert!(!is_secret_path(Path::new("ENVIRONMENT_TEST.md")));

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

/// The git directory is refused with the path named relative to the workspace root, and with no
/// absolute host path anywhere in the refusal.
fn the_refusal_names_rel_only(raw: &str, error: ToolExecutionError, rel: &str) {
	let message = error.to_string();
	assert!(
		message.contains(&format!("'{rel}'")),
		"{raw}: the refusal names the relative path: {message}"
	);
	assert!(
		message.contains("git directory is git's and the harness's to write"),
		"{raw}: the refusal says why: {message}"
	);
	let root = WORKSPACE_ROOT.display().to_string();
	assert!(
		!message.contains(&root)
			&& !message.contains("/home/")
			&& !message.contains("/tmp/")
			&& !message.contains(".worktrees"),
		"{raw}: the refusal names no absolute host path: {message}"
	);
}

/// The root session — no task workspace, the case the regression ran in — cannot write the git
/// directory, under any of its spellings. The tests run in a crate of the real repository, so
/// the root session resolves against it; its own `.git` is a linked worktree's pointer file.
/// Nothing is written: the refusal is the resolver's answer.
#[test]
fn the_root_session_cannot_write_the_git_directory() {
	for (raw, rel) in [
		(".git/config", ".git/config"),
		(".git/hooks/pre-commit", ".git/hooks/pre-commit"),
		(".git/loop/permissions.json", ".git/loop/permissions.json"),
		("sub/.git/config", "sub/.git/config"),
		(".git/./hooks/pre-commit", ".git/hooks/pre-commit"),
		("./.git/config", ".git/config"),
		("x/../.git/config", ".git/config"),
	] {
		let error = resolve_workspace_write_path(raw).expect_err(raw);
		the_refusal_names_rel_only(raw, error, rel);
	}
	// A spelling that only reaches `.git` when `\` is read as a separator is refused too, and
	// named the way the caller meant it.
	let error =
		resolve_workspace_write_path(".git\\hooks\\pre-commit").expect_err("backslash");
	the_refusal_names_rel_only(".git\\hooks\\pre-commit", error, ".git/hooks/pre-commit");

	// Ordinary paths stay writable in the root session, and a name that merely looks like a
	// git name is an ordinary name.
	for raw in [
		"src/main.rs",
		".github/workflows/ci.yml",
		".gitignore",
		"github/note.txt",
	] {
		assert!(
			resolve_workspace_write_path(raw).is_ok(),
			"{raw} stays writable"
		);
	}
}

/// Through the write tools themselves, in a workspace of the test's own: every mutation that
/// resolves a path refuses the git directory, delete and move are refused on both ends, the
/// evasions arrive already resolved, and an ordinary path is written.
#[tokio::test]
async fn the_write_tools_refuse_the_git_directory_end_to_end() {
	use crate::fs_write::{append_file, create_directory, delete_file, move_file, write_file};
	use std::time::{SystemTime, UNIX_EPOCH};
	let nanos = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.expect("clock")
		.as_nanos();
	let temp_root =
		std::env::temp_dir().join(format!("loop-git-guard-{}-{nanos}", std::process::id()));
	fs::create_dir_all(temp_root.join(".git/hooks")).expect("seed .git/hooks");
	fs::create_dir_all(temp_root.join(".git/loop")).expect("seed .git/loop");
	fs::create_dir_all(temp_root.join("sub/.git")).expect("seed sub/.git");
	fs::create_dir_all(temp_root.join("owned")).expect("seed owned");
	fs::write(temp_root.join(".git/loop/permissions.json"), "[]\n").expect("seed grants");
	fs::write(temp_root.join("owned/lib.rs"), "pub fn seed() {}\n").expect("seed owned file");

	let canonical_root = temp_root.canonicalize_plain().expect("canonical temp root");
	let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(canonical_root.clone());

	with_task_workspace(ctx, async {
		// The grant file a kept answer lives in, a hook the harness's next commit would run,
		// and the pointer file of a linked worktree are all refused, by every tool.
		assert!(write_file(".git/config".into(), "planted\n".into()).is_err());
		let error = write_file(".git/hooks/pre-commit".into(), "#!/bin/sh\n".into())
			.expect_err("refused");
		the_refusal_names_rel_only(".git/hooks/pre-commit", error, ".git/hooks/pre-commit");
		assert!(
			append_file(
				".git/loop/permissions.json".into(),
				"[\"fs_write\"]".into(),
				Some(true),
				Some(true)
			)
			.is_err()
		);
		assert!(create_directory(".git/hooks/new".into()).is_err());
		assert!(delete_file(".git/loop/permissions.json".into(), Some(false)).is_err());
		assert!(delete_file(".git".into(), Some(false)).is_err());

		// Delete and move are refused on both ends.
		assert!(move_file("owned/lib.rs".into(), ".git/config".into(), Some(false)).is_err());
		assert!(
			move_file(
				".git/loop/permissions.json".into(),
				"owned/stolen.json".into(),
				Some(false)
			)
			.is_err()
		);

		// The evasions resolve to the same places, and are refused.
		assert!(write_file(".git/./hooks/pre-commit".into(), "x\n".into()).is_err());
		assert!(write_file("./.git/config".into(), "x\n".into()).is_err());
		assert!(write_file("owned/../.git/config".into(), "x\n".into()).is_err());
		assert!(write_file(".git\\config".into(), "x\n".into()).is_err());

		// A nested repository's git directory is refused too.
		assert!(write_file("sub/.git/config".into(), "x\n".into()).is_err());

		// Ordinary paths stay writable through the same tools, and nothing the refusals named
		// landed. (`.gitignore` and `.github/workflows` stay writable in the root session,
		// where the regression ran; inside a delegated task the task-only apparatus list above
		// this guard refuses them, as it did before.)
		assert!(write_file("src/main.rs".into(), "fn main() {}\n".into()).is_ok());
		assert!(write_file("docs/notes.md".into(), "notes\n".into()).is_ok());
		assert!(create_directory("github".into()).is_ok());
		assert!(
			fs::read_to_string(canonical_root.join("src/main.rs"))
				.expect("the ordinary write landed")
				.contains("fn main")
		);
		assert!(!canonical_root.join(".git/config").exists());
		assert!(!canonical_root.join(".git/hooks/pre-commit").exists());
		assert!(!canonical_root.join("owned/stolen.json").exists());
	})
	.await;

	let _ = fs::remove_dir_all(&canonical_root);
}

/// A path that reaches the git directory through a symlink is refused, and in a linked
/// worktree whose `.git` pointer names a directory inside the workspace, that directory and
/// the pointer itself are refused while reading them stays allowed.
#[cfg(unix)]
#[tokio::test]
async fn a_symlink_and_a_worktree_pointer_into_the_git_directory_are_refused() {
	use crate::fs_write::write_file;
	use std::os::unix::fs::symlink;
	use std::time::{SystemTime, UNIX_EPOCH};
	let nanos = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.expect("clock")
		.as_nanos();
	let temp_root =
		std::env::temp_dir().join(format!("loop-git-links-{}-{nanos}", std::process::id()));
	fs::create_dir_all(temp_root.join(".git/hooks")).expect("seed .git/hooks");
	fs::create_dir_all(temp_root.join("owned")).expect("seed owned");
	symlink(".git/hooks", temp_root.join("hook-link")).expect("seed a symlink into .git");
	symlink(".git/config", temp_root.join("cfg-link")).expect("seed a symlink to a git file");

	let canonical_root = temp_root.canonicalize_plain().expect("canonical temp root");
	let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(canonical_root.clone());
	with_task_workspace(ctx, async {
		assert!(write_file("hook-link/pre-commit".into(), "#!/bin/sh\n".into()).is_err());
		assert!(write_file("cfg-link".into(), "planted\n".into()).is_err());
		assert!(write_file("owned/far.rs".into(), "pub fn far() {}\n".into()).is_ok());
	})
	.await;
	let _ = fs::remove_dir_all(&canonical_root);

	// A linked worktree: `.git` is a pointer file, and the directory it names — a relative
	// `gitdir:`, the way git writes it — sits inside the workspace.
	let nanos = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.expect("clock")
		.as_nanos();
	let worktree =
		std::env::temp_dir().join(format!("loop-git-wt-{}-{nanos}", std::process::id()));
	fs::create_dir_all(worktree.join("gitstore/worktrees/wt")).expect("seed the real git dir");
	fs::create_dir_all(worktree.join("owned")).expect("seed owned");
	fs::write(worktree.join(".git"), "gitdir: gitstore/worktrees/wt\n")
		.expect("seed the pointer file");

	let canonical_wt = worktree.canonicalize_plain().expect("canonical worktree");
	let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(canonical_wt.clone());
	with_task_workspace(ctx, async {
		// The pointer file itself is refused, and so is the real directory it names.
		assert!(write_file(".git".into(), "gitdir: elsewhere\n".into()).is_err());
		let error = write_file("gitstore/worktrees/wt/HEAD".into(), "ref: x\n".into())
			.expect_err("refused");
		the_refusal_names_rel_only(
			"gitstore/worktrees/wt/HEAD",
			error,
			"gitstore/worktrees/wt/HEAD",
		);
		// Reading what it refuses to write is not a write, and stays allowed.
		assert!(resolve_workspace_path("gitstore/worktrees/wt/HEAD").is_ok());
		assert!(write_file("owned/far.rs".into(), "pub fn far() {}\n".into()).is_ok());
	})
	.await;
	let _ = fs::remove_dir_all(&canonical_wt);
}

/// The workspace root itself is neither moved elsewhere, moved over, nor deleted, recursive or
/// not: the file tools that could take a whole workspace in one call say so by name, and leave
/// it standing.
#[tokio::test]
async fn the_workspace_root_is_neither_moved_nor_moved_over_nor_deleted() {
	use crate::fs_write::{delete_file, move_file};
	use std::time::{SystemTime, UNIX_EPOCH};
	let nanos = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.expect("clock")
		.as_nanos();
	let temp_root =
		std::env::temp_dir().join(format!("loop-root-{}-{nanos}", std::process::id()));
	fs::create_dir_all(temp_root.join("owned")).expect("seed owned");
	let canonical_root = temp_root.canonicalize_plain().expect("canonical temp root");
	let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(canonical_root.clone());
	with_task_workspace(ctx, async {
		let moved = move_file(".".into(), "owned/moved".into(), Some(false))
			.expect_err("the root is not moved");
		assert!(
			moved
				.to_string()
				.contains("refusing to move workspace root"),
			"{moved}"
		);
		let over = move_file("owned".into(), ".".into(), Some(true))
			.expect_err("nothing is moved over the root");
		assert!(
			over.to_string()
				.contains("refusing to overwrite workspace root"),
			"{over}"
		);
		for recursive in [Some(false), Some(true)] {
			let deleted =
				delete_file(".".into(), recursive).expect_err("the root is not deleted");
			assert!(
				deleted
					.to_string()
					.contains("refusing to delete workspace root"),
				"{deleted}"
			);
		}
	})
	.await;
	assert!(
		canonical_root.join("owned").is_dir(),
		"the workspace stands"
	);
	let _ = fs::remove_dir_all(&canonical_root);
}

/// A `.git` that is itself a symlink to a directory inside the workspace. A write that reaches
/// that directory by its real name has no `.git` in its path, so only the directory behind the
/// symlink says what it is; the earlier test's symlinks point into `.git` and are refused by
/// the name alone.
#[cfg(unix)]
#[tokio::test]
async fn a_git_directory_behind_a_symlink_is_refused_by_its_real_name() {
	use crate::fs_write::write_file;
	use std::os::unix::fs::symlink;
	use std::time::{SystemTime, UNIX_EPOCH};
	let nanos = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.expect("clock")
		.as_nanos();
	let temp_root =
		std::env::temp_dir().join(format!("loop-git-behind-{}-{nanos}", std::process::id()));
	fs::create_dir_all(temp_root.join("gitstore/hooks")).expect("seed the real git directory");
	fs::create_dir_all(temp_root.join("owned")).expect("seed owned");
	symlink("gitstore", temp_root.join(".git")).expect("seed .git as a symlink to it");

	let canonical_root = temp_root.canonicalize_plain().expect("canonical temp root");
	let ctx = SwarmTaskContext::new_root(1, 4).with_worktree(canonical_root.clone());
	with_task_workspace(ctx, async {
		let planted = write_file("gitstore/hooks/pre-commit".into(), "#!/bin/sh\n".into())
			.expect_err("a hook is planted in the git directory");
		assert!(
			planted
				.to_string()
				.contains("the git directory is git's and the harness's to write"),
			"{planted}"
		);
		assert!(write_file("owned/far.rs".into(), "pub fn far() {}\n".into()).is_ok());
	})
	.await;
	assert!(
		!canonical_root.join("gitstore/hooks/pre-commit").exists(),
		"no hook was written"
	);
	let _ = fs::remove_dir_all(&canonical_root);
}
