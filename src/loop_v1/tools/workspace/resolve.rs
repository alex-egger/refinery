//! Path sandboxing, task-scope read/write enforcement, and secret-path policy.

use std::path::{Component, Path, PathBuf};

use rig::tool::ToolExecutionError;

use crate::loop_v1::paths::CanonicalizeExt;
use crate::loop_v1::tools::session::current_session_workspace;

use super::{SwarmTaskContext, TASK_WORKSPACE_CTX, workspace_root};
#[cfg(test)]
use super::{TaskScope, WORKSPACE_ROOT, with_task_workspace};
#[cfg(test)]
use std::fs;

// ── Path Sandboxing ──────────────────────────────────────────────────────────
fn normalize_lexical(path: &Path) -> Result<PathBuf, ToolExecutionError> {
	let mut out = PathBuf::new();
	for comp in path.components() {
		match comp {
			Component::Prefix(p) => out.push(p.as_os_str()),
			Component::RootDir => out.push(comp.as_os_str()),
			Component::CurDir => {}
			Component::ParentDir => {
				if !out.pop() {
					return Err(ToolExecutionError::permission_denied(
						"path escapes root directory",
					));
				}
			}
			Component::Normal(seg) => out.push(seg),
		}
	}
	Ok(out)
}

/// Resolve a user/model-supplied path safely inside [`WORKSPACE_ROOT`].
pub(crate) fn resolve_workspace_path(raw: &str) -> Result<PathBuf, ToolExecutionError> {
	let trimmed = raw.trim();
	if trimmed.is_empty() {
		return Err(ToolExecutionError::other("path cannot be empty"));
	}

	let active_root = workspace_root();
	let input = Path::new(trimmed);
	let joined = if input.is_absolute() {
		input.to_path_buf()
	} else {
		active_root.join(input)
	};

	let normalized = normalize_lexical(&joined)?;

	let mut ancestor = normalized.as_path();
	let mut tail_segments = Vec::new();
	while ancestor.symlink_metadata().is_err() {
		let Some(file_name) = ancestor.file_name() else {
			break;
		};
		tail_segments.push(file_name.to_os_string());
		let Some(parent) = ancestor.parent() else {
			break;
		};
		ancestor = parent;
	}

	let mut resolved = ancestor
		.canonicalize_plain()
		.map_err(|e| ToolExecutionError::other(format!("invalid path '{trimmed}': {e}")))?;

	for seg in tail_segments.into_iter().rev() {
		resolved.push(seg);
	}

	if !resolved.starts_with(&active_root) {
		return Err(ToolExecutionError::permission_denied(format!(
			"path '{trimmed}' resolves outside workspace '{}'",
			active_root.display()
		)));
	}

	// Block direct file access to workspace credential/secret files unless it's an existing directory.
	let is_existing_dir = resolved
		.symlink_metadata()
		.map(|m| m.is_dir())
		.unwrap_or(false);
	if !is_existing_dir && is_secret_path(&resolved) {
		return Err(ToolExecutionError::permission_denied(format!(
			"access to credential/secret file '{}' is blocked by workspace security policy",
			display_relative(&resolved)
		)));
	}

	ensure_workspace_read_allowed(&resolved)?;

	Ok(resolved)
}

fn canonical_rel_in_root(root: &Path, resolved: &Path) -> Result<String, ToolExecutionError> {
	match resolved.strip_prefix(root) {
		Ok(rel) if rel.as_os_str().is_empty() => Ok(".".to_string()),
		Ok(rel) => Ok(rel.to_string_lossy().replace('\\', "/")),
		Err(_) => Err(ToolExecutionError::permission_denied(format!(
			"path '{}' resolves outside workspace '{}'",
			resolved.display(),
			root.display()
		))),
	}
}

fn active_workspace_context() -> Option<SwarmTaskContext> {
	TASK_WORKSPACE_CTX
		.try_with(|ctx| ctx.clone())
		.ok()
		.or_else(current_session_workspace)
}

/// Enforce task-local read scope, including a stable interactive-session fallback.
pub(crate) fn ensure_workspace_read_allowed(
	resolved: &Path,
) -> Result<(), ToolExecutionError> {
	let Some(ctx) = active_workspace_context() else {
		return Ok(());
	};
	if ctx.scope.reads.is_empty() {
		return Ok(());
	}
	let rel = canonical_rel_in_root(&ctx.root, resolved)?;
	if ctx.scope.allows_read_rel(&rel) {
		Ok(())
	} else {
		Err(ToolExecutionError::permission_denied(format!(
			"read access to '{rel}' is denied by task scope (allowed reads: [{}])",
			ctx.scope.effective_reads().join(", ")
		)))
	}
}

/// Enforce task-local write scope, including a stable interactive-session fallback.
pub(crate) fn ensure_workspace_write_allowed(
	resolved: &Path,
) -> Result<(), ToolExecutionError> {
	let Some(ctx) = active_workspace_context() else {
		return Ok(());
	};
	let rel = canonical_rel_in_root(&ctx.root, resolved)?;
	if !ctx.scope.allows_read_rel(&rel) {
		return Err(ToolExecutionError::permission_denied(format!(
			"write access to '{rel}' is denied by task read scope (allowed reads: [{}])",
			ctx.scope.effective_reads().join(", ")
		)));
	}
	if ctx.scope.allows_write_rel(&rel) {
		Ok(())
	} else {
		Err(ToolExecutionError::permission_denied(format!(
			"write access to '{rel}' is denied by task owns scope (allowed owns: [{}])",
			ctx.scope.owns.join(", ")
		)))
	}
}

/// Resolve a user/model-supplied path safely inside [`workspace_root`] and enforce `owns` write scope.
pub(crate) fn resolve_workspace_write_path(raw: &str) -> Result<PathBuf, ToolExecutionError> {
	let resolved = resolve_workspace_path(raw)?;
	ensure_workspace_write_allowed(&resolved)?;
	Ok(resolved)
}

/// Returns `true` if `path` matches a sensitive credential, `.env`, or private key filename
/// that must never be ingested into LLM prompts or mutated by tools.
/// Safe committed templates (e.g. `.env.example`, `.env.sample`, `.env.template`) are allowed.
pub(crate) fn is_secret_path(path: &Path) -> bool {
	let Some(raw_name) = path.file_name().and_then(|n| n.to_str()) else {
		return false;
	};
	let lower = raw_name.to_ascii_lowercase();

	// Safe committed template suffixes are explicitly permitted.
	const SAFE_TEMPLATE_SUFFIXES: &[&str] = &[
		".example",
		".sample",
		".template",
		".dist",
		".schema",
		".md",
	];
	if SAFE_TEMPLATE_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
		return false;
	}

	if lower == ".env"
		|| lower == ".env.toml"
		|| lower.starts_with(".env.")
		|| lower.ends_with(".env")
	{
		return true;
	}

	if matches!(
		lower.as_str(),
		".npmrc"
			| ".pypirc"
			| ".netrc"
			| "id_rsa"
			| "id_ed25519"
			| "id_ecdsa"
			| "id_dsa"
			| "credentials.json"
			| "service-account.json"
	) {
		return true;
	}

	matches!(
		Path::new(&lower).extension().and_then(|e| e.to_str()),
		Some("pem" | "key" | "p12" | "pfx" | "keystore")
	)
}

/// Reject destructive operations (`move_file`, `delete_file`) targeting `.` itself.
pub(crate) fn ensure_not_workspace_root(
	resolved: &Path,
	action: &str,
) -> Result<(), ToolExecutionError> {
	if resolved == workspace_root().as_path() {
		return Err(ToolExecutionError::permission_denied(format!(
			"refusing to {action} workspace root '.'"
		)));
	}
	Ok(())
}

/// Format `path` relative to [`workspace_root`] (returning `"."` for the root itself). Forward
/// slashes on every platform: these strings are read by the model, and an anchor written on one
/// machine has to mean the same on the next.
pub(crate) fn display_relative(path: &Path) -> String {
	let active_root = workspace_root();
	match path.strip_prefix(&active_root) {
		Ok(rel) if rel.as_os_str().is_empty() => ".".to_string(),
		#[cfg(not(windows))]
		Ok(rel) => rel.display().to_string(),
		#[cfg(windows)]
		Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
		Err(_) => path.display().to_string(),
	}
}

#[cfg(test)]
mod tests {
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
		assert!(!is_secret_path(Path::new("src/loop_v1/dotenv.rs")));

		assert!(resolve_workspace_path(".env.toml").is_err());
		assert!(resolve_workspace_path(".env").is_err());
	}

	#[tokio::test]
	async fn task_scope_enforces_read_and_write_denial_across_workspace_tools() {
		use crate::loop_v1::tools::checkpoint::CheckpointWorkspace;
		use crate::loop_v1::tools::fs_read::ReadFile;
		use crate::loop_v1::tools::fs_write::{
			PatchLines, append_file, create_directory, delete_file, move_file, write_file,
		};
		use crate::loop_v1::tools::refactor::RefactorRename;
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
		let temp_root = std::env::temp_dir()
			.join(format!("loop-scope-tools-{}-{nanos}", std::process::id()));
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
}
