//! Conservative projection of durable Convoy state into ProofPatch evidence.
//!
//! A worker report is never treated as verification. `verified` requires both landed receipts and
//! an exact supplied ChangeSpec binding; absent or mismatched specs remain explicitly unverified.

use serde::Serialize;

use refinery_swarm::{
	contract::{EvidenceKind, EvidenceReceipt, TaskContract},
	convoy::{Convoy, ConvoyTask, ConvoyTaskStatus},
};

use refinery_base::Error;
use refinery_swarm::change_spec::{Acceptance, ChangeSpec, STANDARD_ACCEPTANCE};

pub(crate) const EVIDENCE_REPORT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize)]
pub(crate) struct SpecBinding {
	pub fingerprint_algorithm: &'static str,
	pub fingerprint: String,
	pub matches_convoy: bool,
	pub mismatches: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct TaskEvidence {
	pub id: String,
	pub status: String,
	pub role: String,
	pub attempt: u64,
	pub refinery_retries: u32,
	pub branch: Option<String>,
	pub commit_sha: Option<String>,
	pub worktree_git_root: Option<String>,
	pub artifact_summary: Option<String>,
	pub manual_landing: bool,
	pub contract: TaskContract,
	pub evidence: Vec<EvidenceReceipt>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct EvidenceReport {
	pub schema_version: u32,
	pub convoy_id: String,
	pub title: String,
	pub goal: String,
	pub status: String,
	pub landed: bool,
	pub verified: bool,
	pub scope_checked: bool,
	pub observed_duration_secs: Option<u64>,
	pub mandatory_gate: Vec<&'static str>,
	pub focused_acceptance_filter: Option<String>,
	pub spec: Option<SpecBinding>,
	pub tasks: Vec<TaskEvidence>,
	pub limitations: Vec<String>,
}

fn has_matching_landed_receipt(task: &ConvoyTask) -> bool {
	let Some(commit) = task.commit_sha.as_deref() else {
		return false;
	};
	task.evidence.iter().any(|receipt| {
		receipt.kind == EvidenceKind::Landed
			&& receipt.task_id == task.id
			&& receipt.commit_sha.as_deref() == Some(commit)
	})
}

fn overall_status(convoy: &Convoy, landed: bool) -> &'static str {
	let tasks = &convoy.tasks;
	if tasks.is_empty() {
		return "completed_unverified";
	}
	if tasks
		.iter()
		.any(|task| task.status == ConvoyTaskStatus::Failed)
	{
		return "failed";
	}
	if tasks
		.iter()
		.any(|task| task.status == ConvoyTaskStatus::Escalated)
	{
		return "escalated";
	}
	if tasks
		.iter()
		.any(|task| task.status == ConvoyTaskStatus::Running)
	{
		return "running";
	}
	if tasks
		.iter()
		.any(|task| task.status == ConvoyTaskStatus::Pending)
	{
		return "pending";
	}
	if tasks
		.iter()
		.any(|task| task.status == ConvoyTaskStatus::ReadyForRefinery)
	{
		let manual = tasks.iter().any(|task| {
			task.status == ConvoyTaskStatus::ReadyForRefinery
				&& task.effective_contract().manual_landing
		});
		return if manual {
			"awaiting_landing_approval"
		} else {
			"awaiting_refinery"
		};
	}
	if landed {
		"landed"
	} else if tasks
		.iter()
		.all(|task| task.status == ConvoyTaskStatus::Completed)
	{
		"completed_unverified"
	} else {
		"in_progress"
	}
}

fn bind_spec(spec: &ChangeSpec, convoy: &Convoy) -> Result<SpecBinding, Error> {
	let mut mismatches = Vec::new();
	if convoy.title != spec.title {
		mismatches.push(format!(
			"title: spec `{}` != convoy `{}`",
			spec.title, convoy.title
		));
	}
	if convoy.goal != spec.goal {
		mismatches.push("goal differs from the supplied ChangeSpec".into());
	}
	if convoy.tasks.len() != 1 {
		mismatches.push(format!("expected one task, found {}", convoy.tasks.len()));
	}
	if let Some(task) = convoy.tasks.first() {
		if task.id != "change" {
			mismatches.push(format!("task id: expected `change`, found `{}`", task.id));
		}
		if task.touch_paths != spec.allowed_paths {
			mismatches.push("allowed_paths/touch_paths differ".into());
		}
		if task.acceptance_filter != spec.acceptance.test_filter {
			mismatches.push("acceptance.test_filter differs".into());
		}
		if task.max_turns != Some(spec.max_turns) {
			mismatches.push("max_turns differs".into());
		}
		let contract = task.effective_contract();
		if contract.objective != spec.goal {
			mismatches.push("task contract objective differs".into());
		}
		if contract.acceptance != spec.acceptance_contract() {
			mismatches.push(format!(
				"task acceptance contract differs: expected {:?}, got {:?}",
				spec.acceptance_contract(),
				contract.acceptance
			));
		}
		if contract.manual_landing == spec.allow_host_commit {
			mismatches.push("manual_landing/allow_host_commit policy differs".into());
		}
		if task.autonomy.is_none_or(|autonomy| {
			autonomy.max_depth != 1
				|| autonomy.may_delegate
				|| autonomy.max_turns != Some(spec.max_turns)
		}) {
			mismatches.push("task autonomy envelope differs".into());
		}
	}
	Ok(SpecBinding {
		fingerprint_algorithm: "fnv1a64 (non-cryptographic)",
		fingerprint: spec.fingerprint()?,
		matches_convoy: mismatches.is_empty(),
		mismatches,
	})
}

pub(crate) fn evidence_report(
	convoy: &Convoy,
	spec: Option<&ChangeSpec>,
) -> Result<EvidenceReport, Error> {
	let landed = !convoy.tasks.is_empty()
		&& convoy.tasks.iter().all(|task| {
			task.status == ConvoyTaskStatus::Completed && has_matching_landed_receipt(task)
		});
	let binding = spec.map(|spec| bind_spec(spec, convoy)).transpose()?;
	let spec_matches = binding.as_ref().map(|binding| binding.matches_convoy);
	let verified = landed && spec_matches == Some(true);
	let observed_duration_secs = convoy
		.tasks
		.iter()
		.flat_map(|task| &task.evidence)
		.map(|receipt| receipt.recorded_at_secs)
		.max()
		.map(|latest| latest.saturating_sub(convoy.created_at_secs));
	let tasks = convoy
		.tasks
		.iter()
		.map(|task| TaskEvidence {
			id: task.id.clone(),
			status: task.status.as_str().into(),
			role: task.role.as_str().into(),
			attempt: task.attempt,
			refinery_retries: task.refinery_retries,
			branch: task.branch.clone(),
			commit_sha: task.commit_sha.clone(),
			worktree_git_root: task
				.worktree_git_root
				.as_ref()
				.map(|path| path.display().to_string()),
			artifact_summary: task.artifact_summary.clone(),
			manual_landing: task.effective_contract().manual_landing,
			contract: task.effective_contract(),
			evidence: task.evidence.clone(),
		})
		.collect::<Vec<_>>();
	let focused_acceptance_filter = spec
		.map(|spec| spec.acceptance.test_filter.clone())
		.unwrap_or_else(|| {
			(convoy.tasks.len() == 1)
				.then(|| convoy.tasks[0].acceptance_filter.clone())
				.flatten()
		});
	let mut limitations = vec![
		"Convoy does not yet persist a per-convoy token/USD cost ledger.".to_string(),
		"Landed receipts attest to the aggregate Refinery gate; per-command logs are not yet persisted.".to_string(),
		"observed_duration_secs uses Convoy creation and the latest retained receipt, not a monotonic wall-clock deadline.".to_string(),
		"scope_checked remains false because Convoy does not retain a changed-file inventory for independent scope attestation.".to_string(),
		"Base/head revisions, build identity, model identity, and per-convoy diff artifacts are not yet persisted.".to_string(),
		"This report is an unsigned state projection; its spec fingerprint is non-cryptographic and detects drift rather than proving provenance.".to_string(),
	];
	if spec.is_none() {
		limitations.push(
			"No ChangeSpec was supplied; this report is unbound and cannot be verified."
				.into(),
		);
	}
	Ok(EvidenceReport {
		schema_version: EVIDENCE_REPORT_SCHEMA_VERSION,
		convoy_id: convoy.id.clone(),
		title: convoy.title.clone(),
		goal: convoy.goal.clone(),
		status: overall_status(convoy, landed).into(),
		landed,
		verified,
		scope_checked: false,
		observed_duration_secs,
		mandatory_gate: STANDARD_ACCEPTANCE.to_vec(),
		focused_acceptance_filter,
		spec: binding,
		tasks,
		limitations,
	})
}

fn _acceptance_is_default_constructible(_: Acceptance) {}
