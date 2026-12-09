//! Compact and human convoy projections for `list`, `show`, and full rendering.

use serde::Serialize;

use crate::swarm::convoy::{Convoy, ConvoyTask, ConvoyTaskStatus};

use super::status::evidence_kind_label;
use super::{DETAIL_HINT, bounded_first_line, clip_chars};

pub(crate) const COMPACT_CONVOY_LIMIT: usize = 32;
const COMPACT_TASK_LIMIT: usize = 10;
const COMPACT_BRANCH_CHARS: usize = 48;
const COMPACT_SHA_CHARS: usize = 12;

/// Status counts derived only from recorded task states; never inferred from artifact prose.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct TaskCounts {
	pub(crate) total: usize,
	pub(crate) pending: usize,
	pub(crate) running: usize,
	pub(crate) ready_for_refinery: usize,
	pub(crate) completed: usize,
	pub(crate) escalated: usize,
	pub(crate) failed: usize,
}

impl TaskCounts {
	pub(crate) fn from_convoys(convoys: &[Convoy]) -> Self {
		let mut counts = Self::default();
		for convoy in convoys {
			for task in &convoy.tasks {
				counts.total += 1;
				match task.status {
					ConvoyTaskStatus::Pending => counts.pending += 1,
					ConvoyTaskStatus::Running => counts.running += 1,
					ConvoyTaskStatus::ReadyForRefinery => counts.ready_for_refinery += 1,
					ConvoyTaskStatus::Completed => counts.completed += 1,
					ConvoyTaskStatus::Escalated => counts.escalated += 1,
					ConvoyTaskStatus::Failed => counts.failed += 1,
				}
			}
		}
		counts
	}

	pub(crate) fn human_summary(&self) -> String {
		format!(
			"tasks={} pending={} running={} ready={} completed={} escalated={} failed={}",
			self.total,
			self.pending,
			self.running,
			self.ready_for_refinery,
			self.completed,
			self.escalated,
			self.failed
		)
	}
}

/// Honest convoy-level label derived from task statuses. `all_tasks_completed` is only emitted
/// when every recorded task is actually `Completed`.
fn convoy_status_label(convoy: &Convoy) -> &'static str {
	if convoy.tasks.is_empty() {
		return "empty";
	}
	if convoy.tasks.iter().any(|t| {
		matches!(
			t.status,
			ConvoyTaskStatus::Escalated | ConvoyTaskStatus::Failed
		)
	}) {
		"needs_attention"
	} else if convoy
		.tasks
		.iter()
		.any(|t| t.status == ConvoyTaskStatus::ReadyForRefinery)
	{
		"ready_for_refinery"
	} else if convoy
		.tasks
		.iter()
		.any(|t| t.status == ConvoyTaskStatus::Running)
	{
		"running"
	} else if convoy
		.tasks
		.iter()
		.any(|t| t.status == ConvoyTaskStatus::Pending)
	{
		"pending"
	} else if convoy
		.tasks
		.iter()
		.all(|t| t.status == ConvoyTaskStatus::Completed)
	{
		"all_tasks_completed"
	} else {
		"mixed"
	}
}

#[derive(Debug, Serialize)]
struct CompactTask {
	id: String,
	title: String,
	status: &'static str,
	role: &'static str,
	attempt: u64,
	branch: Option<String>,
	commit_sha: Option<String>,
	prompt_chars: usize,
	evidence_count: usize,
	evidence_last_kind: Option<&'static str>,
	artifact_summary: Option<String>,
}

impl CompactTask {
	fn new(task: &ConvoyTask) -> Self {
		Self {
			id: task.id.clone(),
			title: clip_chars(&task.title, 80),
			status: task.status.as_str(),
			role: task.role.as_str(),
			attempt: task.attempt,
			branch: task
				.branch
				.as_deref()
				.map(|b| clip_chars(b, COMPACT_BRANCH_CHARS)),
			commit_sha: task
				.commit_sha
				.as_deref()
				.map(|sha| clip_chars(sha, COMPACT_SHA_CHARS)),
			prompt_chars: task.prompt.chars().count(),
			evidence_count: task.evidence.len(),
			evidence_last_kind: task.evidence.last().map(|e| evidence_kind_label(e.kind)),
			artifact_summary: task
				.artifact_summary
				.as_deref()
				.and_then(bounded_first_line),
		}
	}

	fn human_line(&self) -> String {
		let mut line = format!(
			"  [{}] {} ({}) attempt={}",
			self.status, self.id, self.role, self.attempt
		);
		if let Some(branch) = &self.branch {
			line.push_str(&format!(" branch={branch}"));
		}
		if let Some(sha) = &self.commit_sha {
			line.push_str(&format!(" sha={sha}"));
		}
		line.push_str(&format!(
			" prompt_chars={} evidence={}",
			self.prompt_chars, self.evidence_count
		));
		if let Some(kind) = self.evidence_last_kind {
			line.push_str(&format!(" last={kind}"));
		}
		if let Some(summary) = &self.artifact_summary {
			line.push_str(&format!(" artifact={summary}"));
		}
		line
	}
}

#[derive(Debug, Serialize)]
pub(crate) struct ConvoyView {
	pub(crate) id: String,
	pub(crate) title: String,
	status: &'static str,
	task_counts: TaskCounts,
	tasks: Vec<CompactTask>,
	omitted_tasks: usize,
}

impl ConvoyView {
	fn new(convoy: &Convoy, task_limit: usize) -> Self {
		Self {
			id: convoy.id.clone(),
			title: clip_chars(&convoy.title, 120),
			status: convoy_status_label(convoy),
			task_counts: TaskCounts::from_convoys(std::slice::from_ref(convoy)),
			tasks: convoy
				.tasks
				.iter()
				.take(task_limit)
				.map(CompactTask::new)
				.collect(),
			omitted_tasks: convoy.tasks.len().saturating_sub(task_limit),
		}
	}

	fn human_line(&self) -> String {
		format!(
			"  {} — {} [{}; {}]",
			self.id,
			self.title,
			self.status,
			self.task_counts.human_summary()
		)
	}
}

#[derive(Debug, Serialize)]
pub(crate) struct CompactConvoyList {
	view: &'static str,
	action: &'static str,
	convoy_count: usize,
	task_counts: TaskCounts,
	convoys: Vec<ConvoyView>,
	omitted_convoys: usize,
	hint: &'static str,
}

pub(crate) fn compact_convoy_list(convoys: &[Convoy], limit: usize) -> CompactConvoyList {
	CompactConvoyList {
		view: "compact",
		action: "list",
		convoy_count: convoys.len(),
		task_counts: TaskCounts::from_convoys(convoys),
		convoys: convoys
			.iter()
			.take(limit)
			.map(|c| ConvoyView::new(c, COMPACT_TASK_LIMIT))
			.collect(),
		omitted_convoys: convoys.len().saturating_sub(limit),
		hint: DETAIL_HINT,
	}
}

#[derive(Debug, Serialize)]
pub(crate) struct CompactConvoyShow {
	view: &'static str,
	action: &'static str,
	convoy: ConvoyView,
	hint: &'static str,
}

pub(crate) fn compact_convoy_show(convoy: &Convoy) -> CompactConvoyShow {
	CompactConvoyShow {
		view: "compact",
		action: "show",
		convoy: ConvoyView::new(convoy, COMPACT_TASK_LIMIT),
		hint: DETAIL_HINT,
	}
}

pub(crate) fn render_compact_convoy_list(convoys: &[Convoy]) -> String {
	let compact = compact_convoy_list(convoys, COMPACT_CONVOY_LIMIT);
	let mut lines = vec![format!(
		"Convoys: {} ({})",
		compact.convoy_count,
		compact.task_counts.human_summary()
	)];
	for convoy in &compact.convoys {
		lines.push(convoy.human_line());
	}
	if compact.omitted_convoys > 0 {
		lines.push(format!(
			"... {} more convoy(s); {}",
			compact.omitted_convoys, DETAIL_HINT
		));
	} else {
		lines.push(DETAIL_HINT.to_string());
	}
	lines.join("\n")
}

pub(crate) fn render_compact_convoy_show(convoy: &Convoy) -> String {
	let compact = compact_convoy_show(convoy);
	let view = &compact.convoy;
	let mut lines = vec![format!(
		"{} — {} [{}; {}]",
		view.id,
		view.title,
		view.status,
		view.task_counts.human_summary()
	)];
	for task in &view.tasks {
		lines.push(task.human_line());
	}
	if view.omitted_tasks > 0 {
		lines.push(format!(
			"... {} more task(s); {}",
			view.omitted_tasks, DETAIL_HINT
		));
	}
	lines.push(DETAIL_HINT.to_string());
	lines.join("\n")
}

pub(crate) fn render_convoy(convoy: &Convoy) -> String {
	let mut out = format!(
		"{} — {}\nGoal: {}\nTasks ({}):",
		convoy.id,
		convoy.title,
		convoy.goal,
		convoy.tasks.len()
	);
	for task in &convoy.tasks {
		out.push_str(&format!(
			"\n  [{}] {} ({})",
			task.status.as_str(),
			task.id,
			task.role.as_str()
		));
		if !task.depends_on.is_empty() {
			out.push_str(&format!(" depends_on={}", task.depends_on.join(",")));
		}
		if let Some(id) = task.subagent_id {
			out.push_str(&format!(" subagent=#{id}"));
		}
		if let Some(branch) = &task.branch {
			out.push_str(&format!(" branch={branch}"));
		}
		if let Some(sha) = &task.commit_sha {
			out.push_str(&format!(
				" commit={}",
				sha.chars().take(12).collect::<String>()
			));
		}
		if !task.evidence.is_empty() {
			let last_kind = task
				.evidence
				.last()
				.map(|receipt| evidence_kind_label(receipt.kind))
				.unwrap_or("unknown");
			out.push_str(&format!(
				" evidence={} last={}",
				task.evidence.len(),
				last_kind
			));
		}
		if let Some(summary) = &task.artifact_summary {
			let line = summary.lines().next().unwrap_or_default();
			out.push_str(&format!(
				"\n      {}",
				line.chars().take(180).collect::<String>()
			));
		}
	}
	out
}

#[cfg(test)]
mod tests;
