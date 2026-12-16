//! Path sandboxing, task-scope read/write enforcement, and secret-path policy.

use std::path::{Component, Path, PathBuf};

use rig::tool::ToolExecutionError;

use crate::session::current_session_workspace;
use refinery_base::paths::CanonicalizeExt;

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

/// Resolve a user/model-supplied path safely inside [`refinery_base::WORKSPACE_ROOT`].
pub fn resolve_workspace_path(raw: &str) -> Result<PathBuf, ToolExecutionError> {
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
		// The refusal stays in the workspace's own terms: the path as it was given, and which
		// boundary it crossed. An absolute path of the host would tell whoever led the model
		// here who and where its user is.
		let boundary = if super::is_isolated_worktree() {
			"the task's worktree"
		} else {
			"the workspace"
		};
		return Err(ToolExecutionError::permission_denied(format!(
			"path '{trimmed}' resolves outside {boundary}"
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
		// Said in the workspace's own words too: where the path sits inside the workspace,
		// never the absolute paths of the task's root or the host's home beside it.
		Err(_) => Err(ToolExecutionError::permission_denied(format!(
			"path '{}' resolves outside this task's own root",
			display_relative(resolved)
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
pub fn ensure_workspace_read_allowed(resolved: &Path) -> Result<(), ToolExecutionError> {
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
pub fn ensure_workspace_write_allowed(resolved: &Path) -> Result<(), ToolExecutionError> {
	// Above every scope, in the root session and a delegated task alike: no context, no grant,
	// and no `owns` lets a model-driven write into the git directory.
	super::protected::refuse_git_dir_write(resolved)?;
	let Some(ctx) = active_workspace_context() else {
		return Ok(());
	};
	let rel = canonical_rel_in_root(&ctx.root, resolved)?;
	// Below the task scope: inside a task workspace the harness's own verification apparatus is
	// never writable, whatever `owns` says. The interactive root session is unaffected.
	if TASK_WORKSPACE_CTX.try_with(|_| ()).is_ok() && super::protected::is_protected_rel(&rel)
	{
		return Err(ToolExecutionError::permission_denied(format!(
			"write access to '{rel}' is denied: it is part of the harness's own verification apparatus, which a delegated task may not modify"
		)));
	}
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
pub fn resolve_workspace_write_path(raw: &str) -> Result<PathBuf, ToolExecutionError> {
	let resolved = resolve_workspace_path(raw)?;
	// The resolved path is checked in `ensure_workspace_write_allowed`; the raw spelling is
	// checked here, because only it can carry a `\` that pretends to be a separator.
	super::protected::refuse_git_dir_alias(&resolved, raw)?;
	ensure_workspace_write_allowed(&resolved)?;
	Ok(resolved)
}

/// Returns `true` if `path` matches a sensitive credential, `.env`, or private key filename
/// that must never be ingested into LLM prompts or mutated by tools.
/// Safe committed templates (e.g. `.env.example`, `.env.sample`, `.env.template`) are allowed.
pub fn is_secret_path(path: &Path) -> bool {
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

	// An env file without the dot in front is one too: `env.toml` is read for what `.env` is.
	if lower == ".env"
		|| lower == ".env.toml"
		|| lower.starts_with(".env.")
		|| lower.ends_with(".env")
		|| refinery_base::dotenv::env_file_names().contains(&lower.as_str())
	{
		return true;
	}

	if matches!(
		lower.as_str(),
		".npmrc"
			| ".pypirc"
			| ".netrc"
			| "_netrc"
			| ".git-credentials"
			| ".envrc"
			| "credentials"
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
pub fn ensure_not_workspace_root(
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
pub fn display_relative(path: &Path) -> String {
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
mod tests;
