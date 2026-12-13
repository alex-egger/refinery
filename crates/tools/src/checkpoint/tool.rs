//! The `CheckpointWorkspace` tool: arguments, schema, and save/restore/list/diff dispatch.

use serde::Deserialize;
use serde_json::{Value, json};

use rig::tool::ToolExecutionError;

use refinery_base::build_info::compare_source_revisions;

use super::{CHECKPOINT_MGR, CheckpointProvenance};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CheckpointArgs {
	/// Action: 'save', 'restore', 'list', or 'diff'
	pub action: String,
	/// Optional checkpoint identifier (e.g. 'before-refactor', 'checkpoint-1')
	#[serde(default)]
	pub name: Option<String>,
	/// Optional descriptive note when saving
	#[serde(default)]
	pub note: Option<String>,
	/// Optional list of specific files to include (default: all workspace source files)
	#[serde(default)]
	pub files: Option<Vec<String>>,
}

pub struct CheckpointWorkspace;

impl rig::tool::Tool for CheckpointWorkspace {
	const NAME: &'static str = "checkpoint_workspace";
	type Error = ToolExecutionError;
	type Args = CheckpointArgs;
	type Output = String;

	fn description(&self) -> String {
		"Workspace snapshot manager: 'save', 'restore' (revert changes), 'list', or 'diff'."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"required": ["action"],
			"properties": {
				"action": {
					"type": "string",
					"enum": ["save", "restore", "list", "diff"],
					"description": "Action: save, restore, list, diff"
				},
				"name": {
					"type": "string",
					"description": "Optional checkpoint name (default: auto on save, latest on restore/diff)"
				},
				"note": {
					"type": "string",
					"description": "Optional note on save"
				},
				"files": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Optional file paths to track"
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		self.call_chain(args).await
	}
}

refinery_base::tool_chain!(CheckpointWorkspace, |self, args| checkpoint_exec(args));

pub(super) fn checkpoint_exec(args: CheckpointArgs) -> Result<String, ToolExecutionError> {
	match args.action.as_str() {
		"save" => {
			let cp = CHECKPOINT_MGR.save(
				args.name.as_deref(),
				args.note.as_deref(),
				args.files.as_deref(),
			)?;
			let note_suffix = cp
				.note
				.as_deref()
				.map(|n| format!(" ({n})"))
				.unwrap_or_default();
			let skip_suffix = if cp.skipped_files > 0 {
				format!(", {} large/binary skipped", cp.skipped_files)
			} else {
				String::new()
			};
			let provenance = CheckpointProvenance {
				current_matches: compare_source_revisions(
					cp.source_revision.as_ref(),
					cp.source_revision.as_ref(),
				),
				source_revision: cp.source_revision.clone(),
			};
			Ok(format!(
				"checkpoint_workspace: saved '{}' [{} files, {:.1} KiB{skip_suffix}]{note_suffix}{}",
				cp.name,
				cp.files.len(),
				cp.total_bytes as f64 / 1024.0,
				provenance.suffix(),
			))
		}
		"restore" => {
			let (name, reverted) = CHECKPOINT_MGR.restore(args.name.as_deref())?;
			if reverted.is_empty() {
				Ok(format!(
					"checkpoint_workspace: restored '{name}' (workspace was already identical, 0 files reverted)"
				))
			} else {
				Ok(format!(
					"checkpoint_workspace: restored '{name}' ({} file change(s) reverted):\n{}",
					reverted.len(),
					reverted.join("\n")
				))
			}
		}
		"list" => {
			let list = CHECKPOINT_MGR.list_with_provenance();
			if list.is_empty() {
				return Ok("checkpoint_workspace: 0 saved checkpoints".to_string());
			}
			let lines: Vec<String> = list
				.iter()
				.map(|entry| {
					let note = entry
						.note
						.as_deref()
						.map(|s| format!(" — {s}"))
						.unwrap_or_default();
					let provenance = CheckpointProvenance {
						source_revision: entry.provenance.source_revision.clone(),
						current_matches: entry.provenance.current_matches,
					};
					format!(
						"• {} ({} files){note}{}",
						entry.name,
						entry.file_count,
						provenance.suffix()
					)
				})
				.collect();
			Ok(format!(
				"checkpoint_workspace: {} checkpoint(s):\n{}",
				list.len(),
				lines.join("\n")
			))
		}
		"diff" => {
			let (diffs, provenance) =
				CHECKPOINT_MGR.diff_with_provenance(args.name.as_deref())?;
			if diffs.is_empty() {
				Ok(format!(
					"checkpoint_workspace: 0 modifications relative to checkpoint ✓{}",
					provenance.suffix()
				))
			} else {
				Ok(format!(
					"checkpoint_workspace: {} modified file(s) relative to checkpoint{}:\n{}",
					diffs.len(),
					provenance.suffix(),
					diffs.join("\n")
				))
			}
		}
		other => Err(ToolExecutionError::other(format!(
			"unknown checkpoint action '{other}'; supported: 'save', 'restore', 'list', 'diff'"
		))),
	}
}
