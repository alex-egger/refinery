//! Root-only native tool for landing the CURRENT primary host workspace as one commit.
//!
//! This tool is deliberately absent from Mayor allowlists and delegated tool packs: it is for an
//! explicit user request to land the host workspace itself, never for isolated worktrees or
//! scoped subagents. All Git work is done by the fixed-operation core in
//! [`crate::loop_v1::swarm::worktree`].

use crate::loop_v1::build_info::{compare_source_revisions, source_revision_at};
use std::{
	path::Path,
	sync::atomic::{AtomicUsize, Ordering},
};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::Value;

use crate::loop_v1::{
	swarm::worktree::{
		HostPatchPlan, HostPatchVerification, HostWriteLease, acquire_host_write_lease,
		host_patch_checkpoint_eligible, land_verified_host_patch, validate_host_patch_message,
	},
	tools::{
		cargo::cargo_verify,
		checkpoint::CHECKPOINT_MGR,
		workspace::{self, WORKSPACE_ROOT, active_verify_tracker},
	},
};

/// Only inputs accepted by `commit_host_patch`: a commit message and an optional checkpoint note.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct CommitHostPatchArgs {
	/// Bounded, single-line commit subject for the current primary host workspace.
	pub message: String,
	/// Optional note stored on the full checkpoint taken before the commit.
	#[serde(default)]
	pub note: Option<String>,
}

pub(crate) struct CommitHostPatch;

impl Tool for CommitHostPatch {
	const NAME: &'static str = "commit_host_patch";
	type Error = ToolExecutionError;
	type Args = CommitHostPatchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Land the CURRENT primary host workspace's changes as ONE user-requested commit. Root-only: \
		 refused in isolated worktrees, delegated/scoped workers, and Mayor turns. Runs mandatory \
		 full cargo_verify, saves a full checkpoint, then commits only this workspace's dirty paths; \
		 unrelated staged sibling changes are preserved or refused."
			.to_string()
	}

	fn parameters(&self) -> Value {
		serde_json::json!({
			"type": "object",
			"required": ["message"],
			"additionalProperties": false,
			"properties": {
				"message": {
					"type": "string",
					"description": "Bounded single-line commit message."
				},
				"note": {
					"type": "string",
					"description": "Optional note on the pre-commit checkpoint."
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		commit_host_patch_exec(args).await
	}
}

static HOST_PATCH_LEASE_SEQ: AtomicUsize = AtomicUsize::new(1);

fn ensure_primary_host_context() -> Result<(), ToolExecutionError> {
	if workspace::is_isolated_worktree() || workspace::workspace_root() != *WORKSPACE_ROOT {
		return Err(ToolExecutionError::other(
			"commit_host_patch is root-only: it lands the current primary host workspace, not an isolated worktree",
		));
	}
	if workspace::current_task_context().is_some() {
		return Err(ToolExecutionError::other(
			"commit_host_patch is root-only: delegated workers cannot land the host workspace",
		));
	}
	if workspace::active_task_scope().is_some_and(|scope| !scope.is_unrestricted()) {
		return Err(ToolExecutionError::other(
			"commit_host_patch is root-only: restricted task scopes cannot land the host workspace",
		));
	}
	Ok(())
}

fn normalized_note(note: Option<String>) -> Result<Option<String>, ToolExecutionError> {
	let Some(note) = note else {
		return Ok(None);
	};
	let trimmed = note.trim();
	if trimmed.is_empty() {
		return Ok(None);
	}
	if trimmed.chars().count() > 512 || trimmed.chars().any(char::is_control) {
		return Err(ToolExecutionError::other(
			"checkpoint note must be a bounded single-line string",
		));
	}
	Ok(Some(trimmed.to_string()))
}

fn acquire_landing_lease(workspace_root: &Path) -> Result<HostWriteLease, ToolExecutionError> {
	let seq = HOST_PATCH_LEASE_SEQ.fetch_add(1, Ordering::Relaxed);
	let task_id = (std::process::id() as usize)
		.saturating_mul(1_000_000)
		.saturating_add(seq);
	acquire_host_write_lease(workspace_root, task_id, "commit_host_patch")
		.map_err(ToolExecutionError::other)
}

fn save_and_prove_checkpoint(
	plan: &HostPatchPlan,
	note: Option<&str>,
) -> Result<String, String> {
	let checkpoint = CHECKPOINT_MGR
		.save(None, note, None)
		.map_err(|e| e.to_string())?;
	if !checkpoint.is_full {
		return Err(
			"commit_host_patch requires a FULL checkpoint before committing".to_string(),
		);
	}
	if checkpoint.root != plan.workspace_root {
		return Err(format!(
			"checkpoint '{}' covers '{}', not the active host workspace '{}'",
			checkpoint.name,
			checkpoint.root.display(),
			plan.workspace_root.display()
		));
	}
	let (name, files) = CHECKPOINT_MGR
		.get_checkpoint_files(&checkpoint.name)
		.map_err(|e| e.to_string())?;
	let mut missing = Vec::new();
	for rel in &plan.dirty {
		if host_patch_checkpoint_eligible(&plan.workspace_root, rel)
			&& !files.contains_key(rel.as_str())
		{
			missing.push(rel.clone());
		}
	}
	if !missing.is_empty() {
		missing.sort();
		return Err(format!(
			"full checkpoint '{name}' is missing eligible dirty file(s): {}",
			missing
				.iter()
				.take(8)
				.cloned()
				.collect::<Vec<_>>()
				.join(", ")
		));
	}
	Ok(checkpoint.name)
}

fn render_outcome(outcome: crate::loop_v1::swarm::worktree::HostPatchOutcome) -> String {
	let mut rendered = format!(
		"commit_host_patch: committed `{}` on `{}` (checkpoint '{}', {} file(s), {}, source_rev={})",
		outcome.commit_sha,
		outcome.branch,
		outcome.checkpoint_name,
		outcome.changed_file_count,
		outcome.verified_badge,
		outcome.source_revision.fingerprint
	);
	rendered.push_str("\nchanged files (workspace-relative):");
	for path in &outcome.changed_files {
		rendered.push_str(&format!("\n  - {path}"));
	}
	if outcome.changed_files_omitted > 0 {
		rendered.push_str(&format!(
			"\n  - ... {} more path(s) omitted",
			outcome.changed_files_omitted
		));
	}
	rendered.push_str("\ndiffstat:\n");
	if outcome.diff_stat.is_empty() {
		rendered.push_str("(unavailable)");
	} else {
		rendered.push_str(&outcome.diff_stat);
	}
	rendered
}

/// Synchronous verification/lease/preflight boundary around the async native tool call.
async fn commit_host_patch_exec(
	args: CommitHostPatchArgs,
) -> Result<String, ToolExecutionError> {
	validate_host_patch_message(&args.message).map_err(ToolExecutionError::other)?;
	let note = normalized_note(args.note)?;
	ensure_primary_host_context()?;

	let workspace_root = WORKSPACE_ROOT.clone();
	let _lease = acquire_landing_lease(&workspace_root)?;

	// Mandatory full verification first: `auto_fmt = true` can edit files, so checkpointing and
	// committing happen only afterwards. Filtered/targeted runs never satisfy this boundary.
	let verify_output = cargo_verify(Some(true), Some(false), None)
		.await
		.map_err(|e| ToolExecutionError::other(e.to_string()))?;
	let verification = HostPatchVerification::from_verifier_output(&verify_output)
		.map_err(ToolExecutionError::other)?;
	let tracker = active_verify_tracker();
	if tracker.needs_verification() || tracker.unverified_count() != 0 {
		return Err(ToolExecutionError::other(
			"full verification tracker still reports unverified build files; refusing host patch",
		));
	}
	let verified_source = tracker.verified_source_revision().ok_or_else(|| {
		ToolExecutionError::other(
			"full verification has no source-revision provenance; refusing host patch",
		)
	})?;
	let current_source = source_revision_at(&workspace_root).ok_or_else(|| {
		ToolExecutionError::other(
			"current host source revision is unavailable; refusing host patch",
		)
	})?;
	if compare_source_revisions(Some(&verified_source), Some(&current_source)) != Some(true) {
		return Err(ToolExecutionError::other(
			"host source drifted after full verification; re-run full verification before landing",
		));
	}

	let outcome = land_verified_host_patch(
		&workspace_root,
		&args.message,
		&verification,
		&verified_source,
		|plan| save_and_prove_checkpoint(plan, note.as_deref()),
	)
	.map_err(ToolExecutionError::other)?;

	Ok(render_outcome(outcome))
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::{fs, path::PathBuf, process::Command, sync::atomic::AtomicUsize};

	static TEST_REPO_SEQ: AtomicUsize = AtomicUsize::new(1);

	fn temp_repo() -> PathBuf {
		let seq = TEST_REPO_SEQ.fetch_add(1, Ordering::Relaxed);
		let dir = std::env::temp_dir()
			.join(format!("loop_host_patch_test_{}_{seq}", std::process::id()));
		let _ = fs::remove_dir_all(&dir);
		fs::create_dir_all(&dir).unwrap();
		let status = Command::new("git")
			.args(["init", "-b", "main"])
			.current_dir(&dir)
			.status()
			.unwrap();
		assert!(status.success());
		dir
	}

	#[test]
	fn host_patch_schema_is_constrained_to_message_and_optional_note() {
		let definition = rig::tool::tool_definition(&CommitHostPatch).parameters;
		let Value::Object(root) = definition else {
			panic!("tool definition must be a JSON object");
		};
		let Value::Array(required) = root.get("required").expect("required list") else {
			panic!("required must be a list");
		};
		assert_eq!(required, &vec![Value::String("message".to_string())]);
		let Value::Object(properties) = root.get("properties").expect("properties") else {
			panic!("properties must be an object");
		};
		let mut names: Vec<&String> = properties.keys().collect();
		names.sort();
		assert_eq!(names, vec!["message", "note"]);
		assert_eq!(root.get("additionalProperties"), Some(&Value::Bool(false)));
	}

	#[test]
	fn host_patch_lease_refuses_concurrent_host_writers() {
		let dir = temp_repo();
		let first = acquire_landing_lease(&dir).expect("first lease");
		let conflict = acquire_landing_lease(&dir).expect_err("second writer must be refused");
		assert!(
			conflict.to_string().contains("host write lease conflict"),
			"{conflict}"
		);
		drop(first);
		let third = acquire_landing_lease(&dir).expect("lease available after release");
		drop(third);
		let _ = fs::remove_dir_all(&dir);
	}
}
