//! Human-readable and compact projections of Convoy/worktree state for `swarm_orchestrate`.
//!
//! Compact projections are additive and bounded: they deliberately exclude full prompts,
//! evidence detail arrays, artifact transcripts, and retry logs. Full detail remains available
//! with `summary_only:false`.

use serde::Serialize;

use crate::loop_v1::{
	build_info::{self, BuildProvenance, SourceRevision, compare_source_revisions},
	swarm::{
		EvidenceKind,
		worktree::{ManagedWorktreeInfo, WorktreeMergeClass, worktree_is_actionable},
	},
	tools::{
		NATIVE_TOOL_COUNT,
		workspace::{VerificationTracker, WORKSPACE_VERIFY},
	},
};

#[derive(Debug, Serialize)]
pub(super) struct VerificationStatus {
	verified_source_revision: Option<String>,
	verified_input_count: Option<usize>,
	current_matches: Option<bool>,
	state: &'static str,
}

pub(super) fn verification_status(
	tracker: &VerificationTracker,
	current: Option<&SourceRevision>,
) -> VerificationStatus {
	let verified = tracker.verified_source_revision();
	let current_matches = compare_source_revisions(verified.as_ref(), current);
	let state = if current.is_none() {
		"unknown"
	} else if verified.is_some() {
		if current_matches == Some(true) {
			"current"
		} else {
			"stale"
		}
	} else if tracker.needs_verification() {
		"pending"
	} else {
		"unrecorded"
	};
	VerificationStatus {
		verified_source_revision: verified
			.as_ref()
			.map(|revision| revision.fingerprint.clone()),
		verified_input_count: verified.as_ref().map(|revision| revision.input_count),
		current_matches,
		state,
	}
}

fn verification_line(tracker: &VerificationTracker, build: &BuildProvenance) -> String {
	let current = build.current_source_revision();
	let status = verification_status(tracker, current.as_ref());
	format!(
		"Verification: state={} verified_rev={} inputs={} current_match={}",
		status.state,
		status
			.verified_source_revision
			.as_deref()
			.unwrap_or("unknown"),
		status
			.verified_input_count
			.map_or_else(|| "unknown".to_string(), |count| count.to_string()),
		status
			.current_matches
			.map_or_else(|| "unknown".to_string(), |matches| matches.to_string()),
	)
}
use super::super::convoy::{Convoy, ConvoyTaskStatus};

pub(super) const COMPACT_CONVOY_LIMIT: usize = 32;
const COMPACT_TASK_LIMIT: usize = 10;
const COMPACT_WORKTREE_LIMIT: usize = 12;
const COMPACT_PATH_LIMIT: usize = 8;
const COMPACT_SUMMARY_CHARS: usize = 160;
const COMPACT_BRANCH_CHARS: usize = 48;
const COMPACT_SHA_CHARS: usize = 12;
const DETAIL_HINT: &str = "set summary_only:false for full detail";

fn clip_chars(value: &str, limit: usize) -> String {
	value.chars().take(limit).collect()
}

fn bounded_first_line(value: &str) -> Option<String> {
	let line = value.lines().next().unwrap_or_default().trim();
	if line.is_empty() {
		None
	} else {
		Some(clip_chars(line, COMPACT_SUMMARY_CHARS))
	}
}

fn evidence_kind_label(kind: EvidenceKind) -> &'static str {
	match kind {
		EvidenceKind::WorkerReport => "worker_report",
		EvidenceKind::Landed => "landed",
	}
}

/// Status counts derived only from recorded task states; never inferred from artifact prose.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(super) struct TaskCounts {
	pub(super) total: usize,
	pub(super) pending: usize,
	pub(super) running: usize,
	pub(super) ready_for_refinery: usize,
	pub(super) completed: usize,
	pub(super) escalated: usize,
	pub(super) failed: usize,
}

impl TaskCounts {
	pub(super) fn from_convoys(convoys: &[Convoy]) -> Self {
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

	pub(super) fn human_summary(&self) -> String {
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
	fn new(task: &super::super::convoy::ConvoyTask) -> Self {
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
pub(super) struct ConvoyView {
	pub(super) id: String,
	pub(super) title: String,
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
pub(super) struct CompactConvoyList {
	view: &'static str,
	action: &'static str,
	convoy_count: usize,
	task_counts: TaskCounts,
	convoys: Vec<ConvoyView>,
	omitted_convoys: usize,
	hint: &'static str,
}

pub(super) fn compact_convoy_list(convoys: &[Convoy], limit: usize) -> CompactConvoyList {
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
pub(super) struct CompactConvoyShow {
	view: &'static str,
	action: &'static str,
	convoy: ConvoyView,
	hint: &'static str,
}

pub(super) fn compact_convoy_show(convoy: &Convoy) -> CompactConvoyShow {
	CompactConvoyShow {
		view: "compact",
		action: "show",
		convoy: ConvoyView::new(convoy, COMPACT_TASK_LIMIT),
		hint: DETAIL_HINT,
	}
}

pub(super) fn render_compact_convoy_list(convoys: &[Convoy]) -> String {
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

pub(super) fn render_compact_convoy_show(convoy: &Convoy) -> String {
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

/// Bounded counts for the compact worktree/delivery views.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(super) struct WorktreeCounts {
	pub(super) total: usize,
	pub(super) refinery: usize,
	pub(super) dirty: usize,
	pub(super) merged: usize,
	pub(super) candidate: usize,
	pub(super) unknown: usize,
	pub(super) actionable: usize,
	pub(super) shown: usize,
	pub(super) omitted: usize,
}

impl WorktreeCounts {
	pub(super) fn human_summary(&self) -> String {
		format!(
			"worktrees={} refinery={} dirty={} merged={} actionable={} (candidate={} unknown={})",
			self.total,
			self.refinery,
			self.dirty,
			self.merged,
			self.actionable,
			self.candidate,
			self.unknown
		)
	}
}

#[derive(Debug, Serialize)]
struct CompactWorktree {
	branch: String,
	head_sha: String,
	dir: String,
	dirty: bool,
	is_refinery: bool,
	merge_class: WorktreeMergeClass,
}

fn merge_label(class: WorktreeMergeClass) -> &'static str {
	match class {
		WorktreeMergeClass::Merged => "merged",
		WorktreeMergeClass::Candidate => "candidate",
		WorktreeMergeClass::Unknown => "unknown",
	}
}

impl CompactWorktree {
	fn new(wt: &ManagedWorktreeInfo) -> Self {
		Self {
			branch: wt.branch.clone(),
			head_sha: wt.head_sha.clone(),
			dir: wt
				.path
				.file_name()
				.map(|name| name.to_string_lossy().into_owned())
				.unwrap_or_else(|| "?".to_string()),
			dirty: wt.dirty,
			is_refinery: wt.is_refinery,
			merge_class: wt.merge_class,
		}
	}

	fn human_line(&self) -> String {
		format!(
			"  {} {} {} merge={}{}{}",
			self.branch,
			self.head_sha,
			self.dir,
			merge_label(self.merge_class),
			if self.dirty { " [dirty]" } else { "" },
			if self.is_refinery { " [refinery]" } else { "" }
		)
	}
}

fn worktree_entries(
	worktrees: &[ManagedWorktreeInfo],
	compact: bool,
) -> (Vec<CompactWorktree>, usize) {
	if compact {
		let mut shown = Vec::new();
		let mut omitted = 0;
		for wt in worktrees {
			if worktree_is_actionable(wt) || wt.dirty {
				if shown.len() < COMPACT_WORKTREE_LIMIT {
					shown.push(CompactWorktree::new(wt));
				} else {
					omitted += 1;
				}
			}
		}
		(shown, omitted)
	} else {
		(worktrees.iter().map(CompactWorktree::new).collect(), 0)
	}
}

pub(super) fn worktree_counts(
	worktrees: &[ManagedWorktreeInfo],
	shown: usize,
	omitted: usize,
) -> WorktreeCounts {
	let mut counts = WorktreeCounts {
		total: worktrees.len(),
		shown,
		omitted,
		..WorktreeCounts::default()
	};
	for wt in worktrees {
		if wt.is_refinery {
			counts.refinery += 1;
		}
		if wt.dirty {
			counts.dirty += 1;
		}
		match wt.merge_class {
			WorktreeMergeClass::Merged => counts.merged += 1,
			WorktreeMergeClass::Candidate => counts.candidate += 1,
			WorktreeMergeClass::Unknown => counts.unknown += 1,
		}
		if worktree_is_actionable(wt) {
			counts.actionable += 1;
		}
	}
	counts
}

#[derive(Debug, Serialize)]
pub(super) struct CompactWorktrees {
	view: &'static str,
	action: &'static str,
	counts: WorktreeCounts,
	entries: Vec<CompactWorktree>,
	hint: &'static str,
}

pub(super) fn compact_worktrees(worktrees: &[ManagedWorktreeInfo]) -> CompactWorktrees {
	let (entries, omitted) = worktree_entries(worktrees, true);
	CompactWorktrees {
		view: "compact",
		action: "worktrees",
		counts: worktree_counts(worktrees, entries.len(), omitted),
		entries,
		hint: DETAIL_HINT,
	}
}

pub(super) fn render_compact_worktrees(worktrees: &[ManagedWorktreeInfo]) -> String {
	let compact = compact_worktrees(worktrees);
	let mut lines = vec![compact.counts.human_summary()];
	for entry in &compact.entries {
		lines.push(entry.human_line());
	}
	if compact.entries.is_empty() {
		lines.push("  (no actionable or dirty worktrees)".to_string());
	}
	if compact.counts.omitted > 0 {
		lines.push(format!(
			"... {} more actionable/dirty worktree(s); {}",
			compact.counts.omitted, DETAIL_HINT
		));
	} else {
		lines.push(DETAIL_HINT.to_string());
	}
	lines.join("\n")
}

/// Read-only host facts collected by the dispatch layer. `porcelain` is the raw status text;
/// `landed_verified` is only true when Git ancestry/landed evidence proves integration.
#[derive(Debug, Clone, Default)]
pub(super) struct HostGitFacts {
	pub(super) branch: Option<String>,
	pub(super) head_sha: Option<String>,
	pub(super) porcelain: Option<String>,
	pub(super) landed_verified: bool,
}

#[derive(Debug, Serialize)]
struct HostStatusView {
	branch: String,
	head_sha: String,
	dirty: Option<bool>,
	clean_verified: bool,
	landing_state: &'static str,
	changed_paths: Vec<String>,
	untracked_paths: Vec<String>,
	omitted_paths: usize,
}

#[derive(Debug, Default, Serialize)]
pub(super) struct ConvoyActionCounts {
	pub(super) ready_for_refinery: usize,
	pub(super) running: usize,
	pub(super) escalated: usize,
	pub(super) unresolved_escalations: usize,
}

#[derive(Debug, Serialize)]
pub(super) struct StatusView {
	view: &'static str,
	action: &'static str,
	build: BuildProvenance,
	verification: VerificationStatus,
	host: HostStatusView,
	convoy: ConvoyActionCounts,
	worktrees: WorktreeCounts,
	#[serde(skip_serializing_if = "Option::is_none")]
	worktree_entries: Option<Vec<CompactWorktree>>,
	recommended_next_action: String,
	hint: &'static str,
}

fn landing_state(facts: &HostGitFacts, dirty: Option<bool>) -> &'static str {
	match dirty {
		Some(true) => "present_but_uncommitted",
		Some(false) => {
			let on_main = facts
				.branch
				.as_deref()
				.is_some_and(|branch| branch == "main" || branch == "master");
			if on_main && facts.landed_verified {
				"landed"
			} else if on_main {
				"clean_main_unverified"
			} else {
				"committed_not_landed"
			}
		}
		None => "unknown",
	}
}

fn recommend_next_action(
	state: &str,
	convoy: &ConvoyActionCounts,
	worktrees: &WorktreeCounts,
) -> String {
	if state == "present_but_uncommitted" {
		"Commit or stash host changes before Refinery; this read did not mutate Git."
			.to_string()
	} else if convoy.escalated > 0 || convoy.unresolved_escalations > 0 {
		"Resolve or requeue the escalation(s) before attempting another merge.".to_string()
	} else if convoy.ready_for_refinery > 0 {
		"Run action=refinery to verify and integrate the ready branches.".to_string()
	} else if convoy.running > 0 {
		"Wait for running tasks and re-check with action=status.".to_string()
	} else if worktrees.actionable > 0 {
		"Inspect actionable worktrees with action=worktrees, summary_only:false.".to_string()
	} else {
		"No actionable delivery step is proven; inspect action=show, summary_only:false."
			.to_string()
	}
}

pub(super) fn status_view(
	facts: &HostGitFacts,
	worktrees: &[ManagedWorktreeInfo],
	convoy: ConvoyActionCounts,
	compact: bool,
) -> StatusView {
	let dirty = facts.porcelain.as_deref().map(|s| !s.trim().is_empty());
	let (changed, untracked) = facts
		.porcelain
		.as_deref()
		.map(crate::loop_v1::swarm::worktree::classify_porcelain_paths)
		.unwrap_or_default();
	let path_limit = if compact {
		COMPACT_PATH_LIMIT
	} else {
		usize::MAX
	};
	let omitted_paths =
		changed.len().saturating_sub(path_limit) + untracked.len().saturating_sub(path_limit);
	let (entries, omitted_wt) = worktree_entries(worktrees, compact);
	let counts = worktree_counts(worktrees, entries.len(), omitted_wt);
	let state = landing_state(facts, dirty);
	let recommended = recommend_next_action(state, &convoy, &counts);
	let build = build_info::current(facts.head_sha.as_deref(), NATIVE_TOOL_COUNT);
	let verification =
		verification_status(&WORKSPACE_VERIFY, build.current_source_revision().as_ref());
	StatusView {
		build,
		verification,
		view: if compact { "compact" } else { "full" },
		action: "status",
		host: HostStatusView {
			branch: facts
				.branch
				.clone()
				.unwrap_or_else(|| "unknown".to_string()),
			head_sha: facts
				.head_sha
				.clone()
				.unwrap_or_else(|| "unknown".to_string()),
			clean_verified: dirty == Some(false),
			dirty,
			landing_state: state,
			changed_paths: changed.into_iter().take(path_limit).collect(),
			untracked_paths: untracked.into_iter().take(path_limit).collect(),
			omitted_paths,
		},
		convoy,
		worktrees: counts,
		worktree_entries: if compact { None } else { Some(entries) },
		recommended_next_action: recommended,
		hint: DETAIL_HINT,
	}
}

pub(super) fn render_status_human(view: &StatusView) -> String {
	let host = &view.host;
	let mut lines = vec![format!(
		"Integration status ({})\nHost: branch={} head={} dirty={} landing={} clean_verified={}",
		view.view,
		host.branch,
		host.head_sha,
		host.dirty
			.map_or_else(|| "unknown".to_string(), |d| d.to_string()),
		host.landing_state,
		host.clean_verified
	)];
	lines.push(view.build.human_summary());
	lines.push(verification_line(&WORKSPACE_VERIFY, &view.build));
	if !host.changed_paths.is_empty() {
		lines.push(format!("  changed: {}", host.changed_paths.join(", ")));
	}
	if !host.untracked_paths.is_empty() {
		lines.push(format!("  untracked: {}", host.untracked_paths.join(", ")));
	}
	if host.omitted_paths > 0 {
		lines.push(format!(
			"  ... {} more path(s); full paths via workspace_diff or summary_only:false",
			host.omitted_paths
		));
	}
	lines.push(format!(
		"Convoy: ready={} running={} escalated={} unresolved={}",
		view.convoy.ready_for_refinery,
		view.convoy.running,
		view.convoy.escalated,
		view.convoy.unresolved_escalations
	));
	lines.push(view.worktrees.human_summary());
	if let Some(entries) = &view.worktree_entries {
		for entry in entries {
			lines.push(entry.human_line());
		}
	}
	if view.worktrees.omitted > 0 {
		lines.push(format!(
			"  ... {} more worktree(s); {}",
			view.worktrees.omitted, DETAIL_HINT
		));
	}
	lines.push(format!("Next: {}", view.recommended_next_action));
	lines.push("Full diff/paths: workspace_diff. Full state: summary_only:false.".to_string());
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
mod tests {
	use super::*;
	use crate::loop_v1::swarm::{
		EvidenceReceipt, SwarmRole,
		convoy::{Convoy, ConvoyTask, ConvoyTaskStatus},
	};

	fn convoy_with_evidence(evidence: Vec<EvidenceReceipt>) -> Convoy {
		Convoy {
			id: "convoy-1".into(),
			title: "Human evidence".into(),
			goal: "Surface receipts".into(),
			tasks: vec![ConvoyTask {
				id: "task-1".into(),
				title: "Task".into(),
				prompt: "do work".into(),
				role: SwarmRole::Polecat,
				depends_on: Vec::new(),
				touch_paths: Vec::new(),
				acceptance_filter: None,
				model: None,
				max_turns: None,
				status: ConvoyTaskStatus::Completed,
				attempt: 1,
				subagent_id: Some(7),
				branch: Some("loop/task-1".into()),
				commit_sha: Some("deadbeefcafe".into()),
				worktree_git_root: None,
				artifact_summary: None,
				refinery_retries: 0,
				contract: None,
				autonomy: None,
				tool_policy: None,
				evidence,
			}],
			created_at_secs: 0,
			history: Vec::new(),
		}
	}

	#[test]
	fn render_shows_evidence_count_and_last_receipt_kind() {
		let report = EvidenceReceipt::new(
			EvidenceKind::WorkerReport,
			"convoy-1",
			"task-1",
			1,
			Some(7),
			Some("loop/task-1".into()),
			None,
			"worker report",
		);
		let mut landed = report.clone();
		landed.kind = EvidenceKind::Landed;
		landed.commit_sha = Some("deadbeefcafe".into());
		landed.detail = "merged".into();

		let rendered = render_convoy(&convoy_with_evidence(vec![report, landed]));
		assert!(rendered.contains(" evidence=2 last=landed"), "{rendered}");
	}

	#[test]
	fn render_omits_evidence_when_there_are_no_receipts() {
		let rendered = render_convoy(&convoy_with_evidence(Vec::new()));
		assert!(!rendered.contains(" evidence="), "{rendered}");
	}

	#[test]
	fn render_uses_char_safe_commit_prefix() {
		let mut convoy = convoy_with_evidence(Vec::new());
		let sha = format!("{}deadbeef", "🦀".repeat(9));
		convoy.tasks[0].commit_sha = Some(sha.clone());
		let expected: String = sha.chars().take(12).collect();
		let rendered = render_convoy(&convoy);
		assert!(
			rendered.contains(&format!("commit={expected}")),
			"{rendered}"
		);
		assert!(!rendered.contains(&format!("commit={sha}")));
		assert!(!rendered.contains('\u{fffd}'));
	}

	#[test]
	fn compact_payload_excludes_prompts_evidence_details_and_transcripts() {
		let mut convoy = convoy_with_evidence(vec![EvidenceReceipt::new(
			EvidenceKind::WorkerReport,
			"convoy-1",
			"task-1",
			1,
			None,
			None,
			None,
			"SECRET_EVIDENCE_DETAIL_LOG",
		)]);
		convoy.tasks[0].prompt = "SECRET_FULL_PROMPT".into();
		convoy.tasks[0].artifact_summary =
			Some("SECRET_ARTIFACT_TRANSCRIPT\nsecond line".into());
		convoy.tasks[0].refinery_retries = 9;

		let json = serde_json::to_string(&compact_convoy_show(&convoy)).expect("compact JSON");
		assert!(json.contains("\"prompt_chars\":18"), "{json}");
		assert!(json.contains("\"evidence_count\":1"));
		assert!(json.contains("\"evidence_last_kind\":\"worker_report\""));
		assert!(!json.contains("SECRET_FULL_PROMPT"), "{json}");
		assert!(!json.contains("SECRET_EVIDENCE_DETAIL_LOG"), "{json}");
		assert!(json.contains("SECRET_ARTIFACT_TRANSCRIPT"), "{json}");
		assert!(!json.contains("second line"), "{json}");
		assert!(!json.contains("refinery_retries"), "{json}");
		let human = render_compact_convoy_show(&convoy);
		assert!(human.contains("prompt_chars=18"), "{human}");
		assert!(!human.contains("SECRET_FULL_PROMPT"), "{human}");
		assert!(!human.contains("SECRET_EVIDENCE_DETAIL_LOG"), "{human}");
		assert!(!human.contains("second line"), "{human}");
	}

	#[test]
	fn compact_list_bounds_entries_and_reports_omissions() {
		let convoy = convoy_with_evidence(Vec::new());
		let convoys: Vec<Convoy> = (0..(COMPACT_CONVOY_LIMIT + 3))
			.map(|i| Convoy {
				id: format!("convoy-{i}"),
				..convoy.clone()
			})
			.collect();
		let compact = compact_convoy_list(&convoys, COMPACT_CONVOY_LIMIT);
		assert_eq!(compact.convoys.len(), COMPACT_CONVOY_LIMIT);
		assert_eq!(compact.omitted_convoys, 3);
		assert_eq!(compact.task_counts.completed, convoys.len());
		let human = render_compact_convoy_list(&convoys);
		assert!(human.contains("3 more convoy(s)"), "{human}");
		assert!(!human.contains("SECRET"), "{human}");
	}

	#[test]
	fn compact_convoy_status_claim_requires_completed_tasks() {
		let mut convoy = convoy_with_evidence(Vec::new());
		convoy.tasks[0].status = ConvoyTaskStatus::ReadyForRefinery;
		assert_eq!(convoy_status_label(&convoy), "ready_for_refinery");
		convoy.tasks[0].status = ConvoyTaskStatus::Completed;
		assert_eq!(convoy_status_label(&convoy), "all_tasks_completed");
	}

	#[test]
	fn external_source_edit_makes_verification_stale() {
		let root =
			std::env::temp_dir().join(format!("agent-loop-status-rev-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&root);
		std::fs::create_dir_all(root.join("src")).unwrap();
		std::fs::write(
			root.join("Cargo.toml"),
			"[package]\nname='status-rev'\nversion='0.1.0'\n",
		)
		.unwrap();
		std::fs::write(root.join("build.rs"), "fn main() {}\n").unwrap();
		std::fs::write(root.join("src/lib.rs"), "pub fn before() {}\n").unwrap();
		let tracker = VerificationTracker::new();
		let verified = crate::loop_v1::build_info::source_revision_at(&root).unwrap();
		assert!(tracker.record_full_verify_for_gen(0, Some(verified.clone())));
		assert_eq!(
			verification_status(&tracker, Some(&verified)).state,
			"current"
		);
		std::fs::write(root.join("src/lib.rs"), "pub fn after() {}\n").unwrap();
		let current = crate::loop_v1::build_info::source_revision_at(&root).unwrap();
		let view = verification_status(&tracker, Some(&current));
		assert_eq!(view.state, "stale");
		assert_eq!(view.current_matches, Some(false));
		assert_eq!(
			view.verified_source_revision.as_deref(),
			Some(verified.fingerprint.as_str())
		);
		let _ = std::fs::remove_dir_all(root);
	}
	#[test]
	fn status_view_distinguishes_uncommitted_from_unverified_main() {
		let facts = HostGitFacts {
			branch: Some("main".into()),
			head_sha: Some("abc123".into()),
			porcelain: Some(" M src/main.rs\n?? scratch.txt\n".into()),
			landed_verified: false,
		};
		let view = status_view(&facts, &[], ConvoyActionCounts::default(), true);
		assert_eq!(view.host.landing_state, "present_but_uncommitted");
		assert_eq!(view.host.dirty, Some(true));
		assert_eq!(view.host.changed_paths, vec!["src/main.rs"]);
		assert_eq!(view.host.untracked_paths, vec!["scratch.txt"]);
		assert!(view.recommended_next_action.contains("Commit or stash"));

		let clean = HostGitFacts {
			porcelain: Some(String::new()),
			..facts
		};
		let view = status_view(&clean, &[], ConvoyActionCounts::default(), true);
		assert_eq!(view.host.landing_state, "clean_main_unverified");
		assert!(view.host.clean_verified);
	}

	#[test]
	fn status_json_is_compact_and_full_keeps_paths() {
		let facts = HostGitFacts {
			branch: Some("feature".into()),
			head_sha: Some("deadbeefcafe".into()),
			porcelain: Some(" M one\n M two\n?? three\n".into()),
			landed_verified: true,
		};
		let compact = status_view(&facts, &[], ConvoyActionCounts::default(), true);
		let json = serde_json::to_string(&compact).expect("compact status JSON");
		assert!(json.contains("\"view\":\"compact\""), "{json}");
		assert!(json.contains("\"build\""), "{json}");
		assert!(json.contains("\"restart_required\""), "{json}");
		assert_eq!(compact.build.native_tool_count, NATIVE_TOOL_COUNT);
		assert!(
			compact
				.build
				.current_input_count
				.is_some_and(|count| count > 0)
		);
		let human = render_status_human(&compact);
		assert!(human.contains("Build: state="), "{human}");
		assert!(!json.contains("worktree_entries"), "{json}");
		assert!(!json.contains("\"landed\""), "{json}");
		let full = status_view(&facts, &[], ConvoyActionCounts::default(), false);
		let full_json = serde_json::to_string(&full).expect("full status JSON");
		assert!(full_json.contains("worktree_entries"), "{full_json}");
		assert!(full_json.contains("\"view\":\"full\""));
	}
}
