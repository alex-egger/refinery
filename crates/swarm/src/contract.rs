//! Persisted task contracts, autonomy envelopes, and evidence receipts.
//!
//! These values are plain serde data: [`TaskContract`] and [`AutonomyEnvelope`] are embedded in
//! Convoy task specs/tasks, and [`EvidenceReceipt`] records bounded worker/Refinery observations.
//! Autonomy resolution here is deliberately pure: it only compares envelope values, while role,
//! depth, and configured ceiling are folded in by `resolve_child_envelope`. Path containment
//! stays in `worktree` scope validation and is never duplicated in this module.

use serde::{Deserialize, Deserializer, Serialize};

pub use refinery_base::AutonomyEnvelope;
use refinery_base::Error;

use super::convoy::ConvoyTask;
use super::worker_result::clip_chars;
use refinery_base::MAX_SWARM_DEPTH_CEILING;
use refinery_base::SwarmRole;

/// Upper bound on one evidence detail, counted in Unicode scalar values.
pub(crate) const EVIDENCE_DETAIL_MAX_CHARS: usize = 4096;
/// Maximum number of evidence receipts retained per task; oldest receipts are evicted first.
pub(crate) const MAX_EVIDENCE_PER_TASK: usize = 32;

/// Stable, bounded statement of what a task must achieve.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskContract {
	pub objective: String,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub acceptance: Vec<String>,
	/// Require an explicit operator Refinery action before this task can land on the host.
	/// Legacy contracts default to false, preserving existing automatic-Refinery behavior.
	#[serde(default)]
	pub manual_landing: bool,
}

/// What an evidence receipt observes about a task attempt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
	#[default]
	WorkerReport,
	Landed,
}

/// One bounded, deduplicable observation attached to a Convoy task.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EvidenceReceipt {
	pub kind: EvidenceKind,
	pub convoy_id: String,
	pub task_id: String,
	pub attempt: u64,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub subagent_id: Option<usize>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub branch: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub commit_sha: Option<String>,
	#[serde(deserialize_with = "deserialize_bounded_detail")]
	pub detail: String,
	pub recorded_at_secs: u64,
}

impl EvidenceReceipt {
	/// Construct a receipt, clipping `detail` on Unicode scalar boundaries and timestamping it.
	// These are exactly the struct's own eight fields. A wrapper struct would only move the
	// width one level down and add a name to every call site for no gain.
	#[allow(clippy::too_many_arguments, reason = "all fields of EvidenceReceipt")]
	pub(crate) fn new(
		kind: EvidenceKind,
		convoy_id: impl Into<String>,
		task_id: impl Into<String>,
		attempt: u64,
		subagent_id: Option<usize>,
		branch: Option<String>,
		commit_sha: Option<String>,
		detail: impl AsRef<str>,
	) -> Self {
		Self {
			kind,
			convoy_id: convoy_id.into(),
			task_id: task_id.into(),
			attempt,
			subagent_id,
			branch,
			commit_sha,
			detail: clip_chars(detail.as_ref(), EVIDENCE_DETAIL_MAX_CHARS),
			recorded_at_secs: unix_now(),
		}
	}
}

fn unix_now() -> u64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|d| d.as_secs())
		.unwrap_or(0)
}

fn deserialize_bounded_detail<'de, D: Deserializer<'de>>(
	deserializer: D,
) -> Result<String, D::Error> {
	let raw = String::deserialize(deserializer)?;
	Ok(clip_chars(&raw, EVIDENCE_DETAIL_MAX_CHARS))
}

/// Legacy/default contract for a task: its title as the objective and, when present, a concrete
/// acceptance command derived from the acceptance filter.
pub(crate) fn default_task_contract(
	title: &str,
	acceptance_filter: Option<&str>,
) -> TaskContract {
	let acceptance = match acceptance_filter
		.map(str::trim)
		.filter(|filter| !filter.is_empty())
	{
		Some(filter) => vec![format!("Pass `cargo_test(filter: \"{filter}\")`.")],
		None => Vec::new(),
	};
	TaskContract {
		objective: title.trim().to_string(),
		acceptance,
		manual_landing: false,
	}
}

/// Reject any explicit child request that would amplify its parent's delegation limits.
///
/// `None` means "no explicit envelope": such a child simply inherits its parent. Narrowing depth,
/// disabling delegation, and tightening (or adding) a turn cap are all allowed.
pub(crate) fn validate_no_amplification(
	parent: Option<&AutonomyEnvelope>,
	requested: Option<&AutonomyEnvelope>,
) -> Result<(), Error> {
	let Some(requested) = requested else {
		return Ok(());
	};
	if !valid_max_depth(requested.max_depth) {
		return Err(format!(
			"requested autonomy max_depth {} is outside 1..={MAX_SWARM_DEPTH_CEILING}",
			requested.max_depth
		)
		.into());
	}
	if requested.max_turns == Some(0) {
		return Err("requested autonomy max_turns must be greater than zero".into());
	}

	let Some(parent) = parent else {
		return Ok(());
	};
	if !valid_max_depth(parent.max_depth) {
		return Err(format!(
			"parent autonomy max_depth {} is outside 1..={MAX_SWARM_DEPTH_CEILING}",
			parent.max_depth
		)
		.into());
	}
	if requested.max_depth > parent.max_depth {
		return Err(format!(
			"child autonomy max_depth {} exceeds parent max_depth {}",
			requested.max_depth, parent.max_depth
		)
		.into());
	}
	if !parent.may_delegate && requested.may_delegate {
		return Err("child cannot enable delegation forbidden by parent autonomy".into());
	}
	match (parent.max_turns, requested.max_turns) {
		(Some(parent_cap), None) => {
			Err(format!("child cannot remove parent turn cap of {parent_cap} turns").into())
		}
		(Some(parent_cap), Some(child_cap)) if child_cap > parent_cap => Err(format!(
			"child turn cap {child_cap} exceeds parent turn cap {parent_cap}"
		)
		.into()),
		_ => Ok(()),
	}
}

fn valid_max_depth(max_depth: usize) -> bool {
	(1..=MAX_SWARM_DEPTH_CEILING).contains(&max_depth)
}

/// Resolve the effective envelope for a child at `depth`.
///
/// Effective depth is the minimum of parent (or the configured ceiling when there is no parent),
/// explicit request, configuration, and the hard ceiling. Delegation additionally requires an
/// orchestrating role that still has depth budget; leaf roles never gain delegation.
/// Pure resolution facade for child-task launchers: both batch prevalidation and launch
/// preparation resolve lineage through this single policy function.
pub(crate) fn resolve_child_envelope(
	parent: Option<&AutonomyEnvelope>,
	requested: Option<&AutonomyEnvelope>,
	role: SwarmRole,
	depth: usize,
	config_max_depth: usize,
) -> Result<AutonomyEnvelope, Error> {
	validate_no_amplification(parent, requested)?;

	let configured_depth = config_max_depth.clamp(1, MAX_SWARM_DEPTH_CEILING);
	let inherited = parent.copied().unwrap_or(AutonomyEnvelope {
		max_depth: configured_depth,
		..AutonomyEnvelope::default()
	});
	if inherited.max_turns == Some(0) {
		return Err("inherited autonomy max_turns is invalid (zero)".into());
	}
	let effective_max_depth = inherited
		.max_depth
		.min(requested.map_or(usize::MAX, |envelope| envelope.max_depth))
		.min(configured_depth)
		.min(MAX_SWARM_DEPTH_CEILING);
	if depth > effective_max_depth {
		return Err(format!(
			"child depth {depth} exceeds effective autonomy max_depth {effective_max_depth}"
		)
		.into());
	}

	Ok(AutonomyEnvelope {
		max_depth: effective_max_depth,
		may_delegate: inherited.may_delegate
			&& requested.is_none_or(|envelope| envelope.may_delegate)
			&& role.can_orchestrate(depth, effective_max_depth),
		max_turns: requested
			.and_then(|envelope| envelope.max_turns)
			.or(inherited.max_turns),
	})
}

impl ConvoyTask {
	/// Persisted contract when present; otherwise the legacy title/filter-derived contract.
	pub fn effective_contract(&self) -> TaskContract {
		self.contract.clone().unwrap_or_else(|| {
			default_task_contract(&self.title, self.acceptance_filter.as_deref())
		})
	}

	/// Record a receipt, replacing a prior observation of the same kind/attempt/branch/commit and
	/// evicting the oldest receipt once the per-task cap is reached.
	pub(crate) fn record_evidence(&mut self, receipt: EvidenceReceipt) {
		if let Some(existing) = self.evidence.iter_mut().find(|prior| {
			prior.kind == receipt.kind
				&& prior.attempt == receipt.attempt
				&& prior.branch == receipt.branch
				&& prior.commit_sha == receipt.commit_sha
		}) {
			*existing = receipt;
			return;
		}
		if self.evidence.len() >= MAX_EVIDENCE_PER_TASK {
			self.evidence.remove(0);
		}
		self.evidence.push(receipt);
	}
}

#[cfg(test)]
mod tests;
