//! Data types for Convoy DAGs and the escalation registry.

use std::path::PathBuf;

use crate::contract::{AutonomyEnvelope, EvidenceReceipt, TaskContract};
use crate::worker_result::clip_chars;
use refinery_base::SwarmRole;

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
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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
	pub tool_policy: Option<super::super::tool_exposure::TaskToolPolicy>,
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

impl ConvoyUpdateRejected {}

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

/// Newest-last cap on feedback entries retained per task.
pub const MAX_TASK_FEEDBACK_ENTRIES: usize = 4;
/// Per-entry bound on stored feedback prose.
pub const MAX_TASK_FEEDBACK_CHARS: usize = 1200;

/// Why one piece of feedback was recorded for a task's next attempt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskFeedbackKind {
	/// The Refinery rejected a verified merge and requeued the task for a fix-up.
	#[default]
	RefineryRejection,
	/// The harness restarted while the task was `Running` and requeued it.
	RestartRecovery,
}

/// Feedback the next attempt of a task must read.
///
/// Deliberately separate from [`ConvoyTask::prompt`]: the task packet clips `prompt` to a
/// bounded field, so feedback appended there was truncated away before a worker could see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskFeedback {
	#[serde(default)]
	pub kind: TaskFeedbackKind,
	/// Generation the feedback describes.
	#[serde(default)]
	pub attempt: u64,
	pub detail: String,
}

/// A process group one of a task's tools started, recorded with the task so a restart can
/// end what the death of the harness left behind. The leader's start time and the boot keep
/// a reused id from ever being signalled; the session's keeps another terminal's live
/// workers untouched. Newest-last, bounded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessGroupRecord {
	/// The boot the ids belong to. A record from an earlier boot is never acted on.
	pub boot_id: String,
	/// The child's process group, whose id is the leader's pid.
	pub pgid: u32,
	/// What /proc said the leader's start time was, in clock ticks since the boot.
	pub leader_start_ticks: u64,
	/// The harness process that started the child, and when it started.
	pub session_pid: u32,
	pub session_start_ticks: u64,
	/// When the spawn was recorded, in seconds since the epoch.
	pub recorded_at_secs: u64,
}

/// How many recorded groups one task keeps. Records whose session is gone are ended and
/// dropped at the next start; this cap only bounds what a long-lived harness collects.
pub const MAX_RECORDED_GROUPS: usize = 16;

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
	/// Newest-last feedback the next attempt must read (Refinery rejections, restart recovery).
	/// Rendered in its own packet section so prompt clipping can never drop it.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub prior_feedback: Vec<TaskFeedback>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub contract: Option<TaskContract>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub autonomy: Option<AutonomyEnvelope>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tool_policy: Option<super::super::tool_exposure::TaskToolPolicy>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub evidence: Vec<EvidenceReceipt>,
	/// Process groups this task's tools started and may still be running, recorded so a
	/// restart can end what the death of the harness left behind.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub process_groups: Vec<ProcessGroupRecord>,
}

impl ConvoyTask {
	/// Record one feedback entry for the next attempt, dropping the oldest beyond the cap.
	pub fn record_feedback(&mut self, kind: TaskFeedbackKind, attempt: u64, detail: String) {
		let detail = clip_chars(detail.trim(), MAX_TASK_FEEDBACK_CHARS);
		if detail.is_empty() {
			return;
		}
		self.prior_feedback.push(TaskFeedback {
			kind,
			attempt,
			detail,
		});
		let overflow = self
			.prior_feedback
			.len()
			.saturating_sub(MAX_TASK_FEEDBACK_ENTRIES);
		if overflow > 0 {
			self.prior_feedback.drain(..overflow);
		}
	}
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
