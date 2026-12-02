//! Data types for Convoy DAGs and the escalation registry.

use std::path::PathBuf;

use crate::loop_v1::swarm::SwarmRole;
use crate::loop_v1::swarm::contract::{AutonomyEnvelope, EvidenceReceipt, TaskContract};

use serde::{Deserialize, Serialize};

/// Execution status of a task inside a [`Convoy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConvoyTaskStatus {
	Pending,
	Running,
	/// Worker finished with a Git commit on `branch` awaiting Refinery merge verification.
	ReadyForRefinery,
	/// Completed (and merged onto workspace branch if code changes were produced).
	Completed,
	/// Halted cleanly via `escalate_blocker` or Refinery conflict awaiting human/Mayor decision.
	Escalated,
	Failed,
}

impl ConvoyTaskStatus {
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Pending => "pending",
			Self::Running => "running",
			Self::ReadyForRefinery => "ready_for_refinery",
			Self::Completed => "completed",
			Self::Escalated => "escalated",
			Self::Failed => "failed",
		}
	}

	pub fn is_terminal_success(self) -> bool {
		matches!(self, Self::Completed | Self::ReadyForRefinery)
	}
}

/// Stable binding between a delegated subagent and one Convoy DAG node.
///
/// `attempt` is the generation claimed for this worker. Completion callbacks carrying a
/// different generation (or a different subagent ID) are rejected instead of mutating the task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConvoyAssignment {
	pub convoy_id: String,
	pub task_id: String,
	#[serde(default)]
	pub attempt: u64,
}

/// Input specification for a single task when creating a [`Convoy`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConvoyTaskSpec {
	pub id: String,
	pub title: String,
	pub prompt: String,
	#[serde(default)]
	pub role: Option<String>,
	#[serde(default)]
	pub depends_on: Vec<String>,
	#[serde(default)]
	pub touch_paths: Vec<String>,
	#[serde(default)]
	pub acceptance_filter: Option<String>,
	#[serde(default)]
	pub model: Option<String>,
	#[serde(default)]
	pub max_turns: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub contract: Option<TaskContract>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub autonomy: Option<AutonomyEnvelope>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tool_policy: Option<super::super::types::tool_exposure::TaskToolPolicy>,
}

/// Why a generation-fenced Convoy update was refused without touching task state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConvoyUpdateRejected {
	/// The convoy or task no longer exists.
	MissingTask,
	/// The durable snapshot could not be written; the in-memory state was left unchanged.
	PersistenceFailed(String),
	/// The task was re-claimed or requeued under a newer generation.
	StaleAttempt { expected: u64, actual: u64 },
	/// The task is bound to another (or no) subagent generation.
	StaleSubagent {
		expected: usize,
		actual: Option<usize>,
	},
}

impl ConvoyUpdateRejected {
	/// True when the caller held a stale generation rather than a missing task.
	#[allow(dead_code)]
	pub fn is_stale(&self) -> bool {
		matches!(self, Self::StaleAttempt { .. } | Self::StaleSubagent { .. })
	}
}

impl std::fmt::Display for ConvoyUpdateRejected {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::MissingTask => f.write_str("convoy task no longer exists"),
			Self::PersistenceFailed(error) => {
				write!(f, "convoy state persistence failed: {error}")
			}
			Self::StaleAttempt { expected, actual } => {
				write!(f, "stale attempt {expected} (current attempt {actual})")
			}
			Self::StaleSubagent { expected, actual } => {
				write!(f, "stale subagent #{expected} (current: {actual:?})")
			}
		}
	}
}

impl std::error::Error for ConvoyUpdateRejected {}

/// Archived launch/result pointers from a superseded attempt, retained for inspection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConvoyTaskHistory {
	/// Task whose superseded pointers are archived here.
	#[serde(default)]
	pub task_id: String,
	#[serde(default)]
	pub attempt: u64,
	#[serde(default)]
	pub status: String,
	#[serde(default)]
	pub branch: Option<String>,
	#[serde(default)]
	pub commit_sha: Option<String>,
	#[serde(default)]
	pub worktree_git_root: Option<PathBuf>,
	#[serde(default)]
	pub artifact_summary: Option<String>,
	#[serde(default)]
	pub note: Option<String>,
	#[serde(default)]
	pub recorded_at_secs: u64,
}

/// Live runtime state of a single task node in a [`Convoy`] DAG.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConvoyTask {
	pub id: String,
	pub title: String,
	pub prompt: String,
	pub role: SwarmRole,
	pub depends_on: Vec<String>,
	pub touch_paths: Vec<String>,
	pub acceptance_filter: Option<String>,
	pub model: Option<String>,
	pub max_turns: Option<usize>,
	pub status: ConvoyTaskStatus,
	/// Monotonic worker generation; bumped on every claim/requeue so stale callbacks are ignored.
	#[serde(default)]
	pub attempt: u64,
	pub subagent_id: Option<usize>,
	pub branch: Option<String>,
	pub commit_sha: Option<String>,
	pub worktree_git_root: Option<PathBuf>,
	pub artifact_summary: Option<String>,
	pub refinery_retries: u32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub contract: Option<TaskContract>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub autonomy: Option<AutonomyEnvelope>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tool_policy: Option<super::super::types::tool_exposure::TaskToolPolicy>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub evidence: Vec<EvidenceReceipt>,
}

/// A cohesive DAG wave of tasks coordinated across Git worktrees.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Convoy {
	pub id: String,
	pub title: String,
	pub goal: String,
	pub tasks: Vec<ConvoyTask>,
	pub created_at_secs: u64,
	/// Superseded branch/worktree/commit pointers preserved across requeues and restarts.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub history: Vec<ConvoyTaskHistory>,
}

/// Structured blocker surfaced by `escalate_blocker` or Refinery merge failure.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EscalationRecord {
	/// Worker generation that raised the escalation; `0` on records written before generations
	/// were recorded (only safe to requeue while the task is still `Escalated`).
	#[serde(default)]
	pub attempt: u64,
	pub id: usize,
	pub subagent_id: Option<usize>,
	pub convoy_id: Option<String>,
	pub convoy_task_id: Option<String>,
	pub branch: Option<String>,
	pub summary: String,
	pub details: String,
	pub options: Vec<String>,
	pub resolved: bool,
	pub resolution: Option<String>,
	pub created_at_secs: u64,
}
