//! Subagent registry, lifecycle notifications, telemetry helpers, and live counters.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, RwLock};

use serde::{Deserialize, Serialize};
use tokio::sync::{Semaphore, broadcast};

use crate::worker_result::StructuredWorkerResult;
use refinery_base::{TurnUsageSummary, accounting::unpriced};
use refinery_budget::DEFAULT_SUBAGENT_MAX_TURNS;
use refinery_tools::workspace::{WorkerVerificationEvidence, WorkerVerificationState};

/// Live record of a delegated child subagent task.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubagentRecord {
	pub id: usize,
	pub role: String,
	pub model: String,
	pub prompt: String,
	pub status: String, // "queued", "running", "completed", "failed", "cancelled"
	/// Whether this worker was enqueued in the non-blocking background pool.
	#[serde(default)]
	pub background: bool,
	/// Interactive TUI session that originated this worker, when known.
	/// Legacy callers remain `None` and stay visible to the global helpers.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub interactive_session: Option<u64>,

	pub elapsed_ms: u64,
	#[serde(default)]
	pub turns_used: usize,
	#[serde(default = "default_record_max_turns")]
	pub max_turns: usize,
	#[serde(default)]
	pub tokens_used: u64,
	/// Provider-reported input tokens, when available; zero is not used as an availability sentinel.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub prompt_tokens: Option<u64>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub completion_tokens: Option<u64>,
	#[serde(default)]
	pub cached_tokens: u64,
	#[serde(default)]
	pub cost_usd: f64,
	/// Whether at least one provider response included a real cost field (including a reported zero).
	#[serde(default)]
	pub cost_reported: bool,
	/// How many of the worker's turns named no price at all, so `cost_usd` is not the whole of
	/// what the worker took.
	#[serde(default)]
	pub unpriced_calls: u64,
	#[serde(default)]
	pub retries: u32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub budget_exhausted: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub result: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub structured: Option<StructuredWorkerResult>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,
	/// The witness's last verdict that spoke, as `nudge: ...` or `abort: ...`; a healthy run
	/// says nothing. Told to the record through the run's telemetry.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub witness: Option<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub steering_notes: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub owns: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub reads: Vec<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub branch: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub worktree: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub base_revision: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub head_revision: Option<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub changed_files: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub off_scope_files: Vec<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub diff_stat: Option<String>,
	/// Set when the harness measured, through git, that the worker's branch held no commit over
	/// its base at the finish boundary; the value is the base it was measured against. A research
	/// task may rightly end with no change, so this is a fact shown, not a failure.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub empty_branch: Option<String>,
	#[serde(default)]
	pub verification: WorkerVerificationEvidence,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub landed_revision: Option<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub required_tools: Vec<String>,
}

const fn default_record_max_turns() -> usize {
	DEFAULT_SUBAGENT_MAX_TURNS
}

impl SubagentRecord {
	/// IDs of background workers that have already reached a terminal state in the registry.
	///
	/// Used to rebuild wakeups when the live notification stream drops events (or closes), so a
	/// completed background worker is never silently lost by the interactive loop.
	pub fn terminal_background_ids() -> Vec<usize> {
		terminal_background_ids()
	}

	/// Session-scoped counterpart of [`SubagentRecord::terminal_background_ids`].
	pub fn terminal_background_ids_for_session(session: u64) -> Vec<usize> {
		terminal_background_ids_for_session(session)
	}

	/// Originating interactive session of a worker, if recorded.
	pub fn interactive_session_for_task(task_id: usize) -> Option<u64> {
		interactive_session_for_task(task_id)
	}

	/// Per-session lifecycle counts as `(active, queued, completed)`.
	pub fn session_subagent_counts(session: u64) -> (usize, usize, usize) {
		session_subagent_counts(session)
	}

	pub fn delivery_state(&self) -> &str {
		if self.landed_revision.is_some() {
			"landed"
		} else if self.budget_exhausted.is_some() {
			"budget_exhausted"
		} else if self.head_revision.is_some() && self.verification.full_unfiltered {
			"verified_unlanded"
		} else if self.head_revision.is_some() && self.verification.mutations {
			"committed_unverified"
		} else if self.status == "completed"
			&& self.verification.state == WorkerVerificationState::NotRequired
		{
			"completed"
		} else if self.status == "failed" && self.verification.mutations {
			"unverified"
		} else {
			self.status.as_str()
		}
	}
	/// Structured result captured at the finish boundary, if this worker completed.
	/// Kept on the record so clones, serialization, and record pruning retain consistent lifecycles.
	pub fn structured(&self) -> Option<StructuredWorkerResult> {
		self.structured.clone()
	}
}

fn terminal_background_ids() -> Vec<usize> {
	let Ok(records) = SUBAGENT_RECORDS.read() else {
		return Vec::new();
	};
	let mut ids: Vec<usize> = records
		.iter()
		.filter(|record| {
			record.background
				&& matches!(record.status.as_str(), "completed" | "failed" | "cancelled")
		})
		.map(|record| record.id)
		.collect();
	ids.sort_unstable();
	ids.dedup();
	ids
}

/// Real-time lifecycle event emitted across the orchestrator harness.
#[derive(Debug, Clone)]
pub enum SubagentNotification {
	Queued {
		id: usize,
	},
	Started {
		id: usize,
	},
	Completed {
		id: usize,
		elapsed_ms: u64,
		summary: String,
		background: bool,
	},
	Failed {
		id: usize,
		elapsed_ms: u64,
		error: String,
		background: bool,
	},
	Cancelled {
		id: usize,
		elapsed_ms: u64,
		background: bool,
	},
	Steered {
		id: usize,
		directive: String,
	},
	Progress {
		id: usize,
		delta_tokens: u64,
		delta_cached_tokens: u64,
		delta_cost_usd: f64,
	},
}

pub(super) static NEXT_TASK_ID: AtomicUsize = AtomicUsize::new(1);
pub(super) static QUEUED_SUBAGENTS: AtomicUsize = AtomicUsize::new(0);
pub(super) static ACTIVE_SUBAGENTS: AtomicUsize = AtomicUsize::new(0);
pub(super) static COMPLETED_SUBAGENTS: AtomicUsize = AtomicUsize::new(0);
pub(super) static FAILED_SUBAGENTS: AtomicUsize = AtomicUsize::new(0);
/// The registry itself, crate-visible so the board's tests can install a record and take it
/// back out; the write guard keeps every mutation inside this module.
pub(crate) static SUBAGENT_RECORDS: RwLock<Vec<SubagentRecord>> = RwLock::new(Vec::new());
const MAX_SUBAGENT_RECORDS: usize = 2000;

pub(super) fn register_subagent_record(record: SubagentRecord) {
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		if records.len() >= MAX_SUBAGENT_RECORDS {
			let running_or_queued = records
				.iter()
				.filter(|r| r.status == "running" || r.status == "queued")
				.count();
			let target = (MAX_SUBAGENT_RECORDS / 2).max(running_or_queued + 100);
			if records.len() > target {
				let to_drop = records.len() - target;
				let mut dropped = 0;
				records.retain(|r| {
					if dropped < to_drop
						&& (r.status == "completed"
							|| r.status == "failed"
							|| r.status == "cancelled")
					{
						dropped += 1;
						false
					} else {
						true
					}
				});
			}
		}
		records.push(record);
	}
}

/// Interactive session that originated `task_id`, when the worker was launched inside one.
pub fn interactive_session_for_task(task_id: usize) -> Option<u64> {
	SUBAGENT_RECORDS
		.read()
		.ok()?
		.iter()
		.find(|record| record.id == task_id)
		.and_then(|record| record.interactive_session)
}

/// Terminal background workers belonging to a single interactive session.
///
/// Workers with no recorded origin (legacy records) are deliberately excluded, so one session
/// never replays another session's wakeups.
pub fn terminal_background_ids_for_session(session: u64) -> Vec<usize> {
	let Ok(records) = SUBAGENT_RECORDS.read() else {
		return Vec::new();
	};
	let mut ids: Vec<usize> = records
		.iter()
		.filter(|record| {
			record.interactive_session == Some(session)
				&& record.background
				&& matches!(record.status.as_str(), "completed" | "failed" | "cancelled")
		})
		.map(|record| record.id)
		.collect();
	ids.sort_unstable();
	ids.dedup();
	ids
}

/// Per-session lifecycle counts as `(active, queued, completed)`.
///
/// Mirrors the global counters: only `running` records are active and only `completed` records
/// are completed; failed/cancelled workers are terminal but stay distinct.
pub fn session_subagent_counts(session: u64) -> (usize, usize, usize) {
	let Ok(records) = SUBAGENT_RECORDS.read() else {
		return (0, 0, 0);
	};
	let mut active = 0;
	let mut queued = 0;
	let mut completed = 0;
	for record in records
		.iter()
		.filter(|record| record.interactive_session == Some(session))
	{
		match record.status.as_str() {
			"running" => active += 1,
			"queued" => queued += 1,
			"completed" => completed += 1,
			_ => {}
		}
	}
	(active, queued, completed)
}

pub(super) fn record_turn_telemetry(
	task_id: usize,
	turn: usize,
	max_turns: usize,
	usage: &TurnUsageSummary,
	elapsed_ms: u64,
) -> (u64, u64, f64) {
	let delta_tokens = usage
		.total_tokens
		.or_else(|| match (usage.input_tokens, usage.output_tokens) {
			(Some(i), Some(o)) => Some(i + o),
			(Some(i), None) => Some(i),
			(None, Some(o)) => Some(o),
			(None, None) => None,
		})
		.unwrap_or(0);
	let delta_cached_tokens = usage.cached_tokens.unwrap_or(0);
	let delta_cost_usd = usage.turn_cost.unwrap_or(0.0);
	if let Ok(mut records) = SUBAGENT_RECORDS.write()
		&& let Some(r) = records.iter_mut().find(|r| r.id == task_id)
	{
		r.turns_used = turn;
		r.max_turns = max_turns;
		r.tokens_used = r.tokens_used.saturating_add(delta_tokens);
		if let Some(input) = usage.input_tokens {
			r.prompt_tokens = Some(r.prompt_tokens.unwrap_or(0).saturating_add(input));
		}
		if let Some(output) = usage.output_tokens {
			r.completion_tokens =
				Some(r.completion_tokens.unwrap_or(0).saturating_add(output));
		}
		r.cached_tokens = r.cached_tokens.saturating_add(delta_cached_tokens);
		if delta_cost_usd.is_finite() && delta_cost_usd > 0.0 {
			r.cost_usd += delta_cost_usd;
		}
		r.cost_reported |= usage
			.turn_cost
			.is_some_and(|cost| cost.is_finite() && cost >= 0.0);
		if unpriced(usage) {
			r.unpriced_calls += 1;
		}
		r.elapsed_ms = elapsed_ms;
	}
	(delta_tokens, delta_cached_tokens, delta_cost_usd)
}

pub(super) fn record_subagent_retry(task_id: usize) {
	if let Ok(mut records) = SUBAGENT_RECORDS.write()
		&& let Some(r) = records.iter_mut().find(|r| r.id == task_id)
	{
		r.retries = r.retries.saturating_add(1);
	}
}

pub(super) fn update_subagent_revision_metadata(
	task_id: usize,
	base_revision: Option<String>,
	head_revision: Option<String>,
	changed_files: Vec<String>,
	off_scope_files: Vec<String>,
	diff_stat: Option<String>,
) {
	if let Ok(mut records) = SUBAGENT_RECORDS.write()
		&& let Some(r) = records.iter_mut().find(|r| r.id == task_id)
	{
		if base_revision.is_some() {
			r.base_revision = base_revision;
		}
		if head_revision.is_some() {
			r.head_revision = head_revision;
		}
		r.changed_files = changed_files;
		r.off_scope_files = off_scope_files;
		r.diff_stat = diff_stat;
	}
}

/// Record, on the worker's own registry entry, that its branch held no commit over `base`.
pub(super) fn mark_empty_branch(task_id: usize, base: &str) {
	if let Ok(mut records) = SUBAGENT_RECORDS.write()
		&& let Some(r) = records.iter_mut().find(|r| r.id == task_id)
	{
		r.empty_branch = Some(base.to_string());
	}
}

pub(super) static SUBAGENT_EVENT_TX: LazyLock<broadcast::Sender<SubagentNotification>> =
	LazyLock::new(|| {
		let (tx, _) = broadcast::channel(1024);
		tx
	});

/// Subscribe to live subagent lifecycle notifications.
pub fn subscribe_subagent_events() -> broadcast::Receiver<SubagentNotification> {
	SUBAGENT_EVENT_TX.subscribe()
}

/// Global concurrency limiter for subagent execution to prevent OS socket exhaustion
/// and LLM rate limit storms when fanning out hundreds or thousands of workers.
pub(super) static SUBAGENT_SEMAPHORE: LazyLock<Arc<Semaphore>> = LazyLock::new(|| {
	let limit = std::env::var("LOOP_MAX_CONCURRENT_SUBAGENTS")
		.ok()
		.and_then(|v| v.parse().ok())
		.unwrap_or(32);
	Arc::new(Semaphore::new(limit))
});

/// Live count of currently executing child subagents.
pub fn active_subagent_count() -> usize {
	ACTIVE_SUBAGENTS.load(Ordering::Relaxed)
}

/// Live count of queued child subagents waiting for worker slots.
pub fn queued_subagent_count() -> usize {
	QUEUED_SUBAGENTS.load(Ordering::Relaxed)
}

/// Total count of completed child subagents in this session.
pub fn completed_subagent_count() -> usize {
	COMPLETED_SUBAGENTS.load(Ordering::Relaxed)
}

/// Total count of failed child subagents in this session.
pub fn failed_subagent_count() -> usize {
	FAILED_SUBAGENTS.load(Ordering::Relaxed)
}

/// Number of retained records without cloning them.
pub(super) fn subagent_record_count() -> usize {
	SUBAGENT_RECORDS.read().map_or(0, |records| records.len())
}

/// Select matching records newest-first, cloning at most `limit` of them.
///
/// Returns the total number of matches separately so callers can report bounded omissions without
/// materializing the entire registry.
pub(super) fn select_subagent_records(
	matches: impl Fn(&SubagentRecord) -> bool,
	limit: usize,
) -> (usize, Vec<SubagentRecord>) {
	let Ok(records) = SUBAGENT_RECORDS.read() else {
		return (0, Vec::new());
	};
	let mut selected = Vec::with_capacity(limit.min(records.len()));
	let mut total_matches = 0;
	for record in records.iter().rev() {
		if !matches(record) {
			continue;
		}
		total_matches += 1;
		if selected.len() < limit {
			selected.push(record.clone());
		}
	}
	(total_matches, selected)
}

/// History of delegated subagent executions in the current session.
pub fn list_subagent_records() -> Vec<SubagentRecord> {
	SUBAGENT_RECORDS
		.read()
		.map(|r| r.clone())
		.unwrap_or_default()
}

/// Retrieve the full record of a specific subagent by task ID.
pub fn get_subagent_record(task_id: usize) -> Option<SubagentRecord> {
	SUBAGENT_RECORDS
		.read()
		.ok()?
		.iter()
		.find(|r| r.id == task_id)
		.cloned()
}
