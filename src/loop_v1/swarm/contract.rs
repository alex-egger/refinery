//! Persisted task contracts, autonomy envelopes, and evidence receipts.
//!
//! These values are plain serde data: [`TaskContract`] and [`AutonomyEnvelope`] are embedded in
//! Convoy task specs/tasks, and [`EvidenceReceipt`] records bounded worker/Refinery observations.
//! Autonomy resolution here is deliberately pure: it only compares envelope values, while role,
//! depth, and configured ceiling are folded in by [`resolve_child_envelope`]. Path containment
//! stays in `worktree` scope validation and is never duplicated in this module.

use serde::{Deserialize, Deserializer, Serialize};

use super::SwarmRole;
use super::convoy::ConvoyTask;
use super::types::MAX_SWARM_DEPTH_CEILING;
use super::worker_result::clip_chars;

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

/// Delegation limits inherited by child tasks.
///
/// The serde/legacy default is neutral (`max_depth` at the hard ceiling, delegation allowed, no
/// turn cap) so an old snapshot never silently narrows a freshly configured swarm. `max_turns`
/// `None` means "no envelope turn cap"; `Some(0)` is a distinct value rejected later at launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutonomyEnvelope {
	pub max_depth: usize,
	pub may_delegate: bool,
	pub max_turns: Option<usize>,
}

impl Default for AutonomyEnvelope {
	fn default() -> Self {
		Self {
			max_depth: MAX_SWARM_DEPTH_CEILING,
			may_delegate: true,
			max_turns: None,
		}
	}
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
) -> Result<(), String> {
	let Some(requested) = requested else {
		return Ok(());
	};
	if !valid_max_depth(requested.max_depth) {
		return Err(format!(
			"requested autonomy max_depth {} is outside 1..={MAX_SWARM_DEPTH_CEILING}",
			requested.max_depth
		));
	}
	if requested.max_turns == Some(0) {
		return Err("requested autonomy max_turns must be greater than zero".to_string());
	}

	let Some(parent) = parent else {
		return Ok(());
	};
	if !valid_max_depth(parent.max_depth) {
		return Err(format!(
			"parent autonomy max_depth {} is outside 1..={MAX_SWARM_DEPTH_CEILING}",
			parent.max_depth
		));
	}
	if requested.max_depth > parent.max_depth {
		return Err(format!(
			"child autonomy max_depth {} exceeds parent max_depth {}",
			requested.max_depth, parent.max_depth
		));
	}
	if !parent.may_delegate && requested.may_delegate {
		return Err("child cannot enable delegation forbidden by parent autonomy".to_string());
	}
	match (parent.max_turns, requested.max_turns) {
		(Some(parent_cap), None) => Err(format!(
			"child cannot remove parent turn cap of {parent_cap} turns"
		)),
		(Some(parent_cap), Some(child_cap)) if child_cap > parent_cap => Err(format!(
			"child turn cap {child_cap} exceeds parent turn cap {parent_cap}"
		)),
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
) -> Result<AutonomyEnvelope, String> {
	validate_no_amplification(parent, requested)?;

	let configured_depth = config_max_depth.clamp(1, MAX_SWARM_DEPTH_CEILING);
	let inherited = parent.copied().unwrap_or(AutonomyEnvelope {
		max_depth: configured_depth,
		..AutonomyEnvelope::default()
	});
	if inherited.max_turns == Some(0) {
		return Err("inherited autonomy max_turns is invalid (zero)".to_string());
	}
	let effective_max_depth = inherited
		.max_depth
		.min(requested.map_or(usize::MAX, |envelope| envelope.max_depth))
		.min(configured_depth)
		.min(MAX_SWARM_DEPTH_CEILING);
	if depth > effective_max_depth {
		return Err(format!(
			"child depth {depth} exceeds effective autonomy max_depth {effective_max_depth}"
		));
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
	pub(crate) fn effective_contract(&self) -> TaskContract {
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
mod tests {

	use super::*;
	use crate::loop_v1::swarm::convoy::ConvoyTaskStatus;

	fn task() -> ConvoyTask {
		ConvoyTask {
			id: "legacy-task".into(),
			title: "Legacy task".into(),
			prompt: "do work".into(),
			role: SwarmRole::Polecat,
			depends_on: vec![],
			touch_paths: vec![],
			acceptance_filter: Some("worker_result".into()),
			model: None,
			max_turns: None,
			status: ConvoyTaskStatus::Pending,
			attempt: 0,
			subagent_id: None,
			branch: None,
			commit_sha: None,
			worktree_git_root: None,
			artifact_summary: None,
			refinery_retries: 0,
			contract: None,
			autonomy: None,
			tool_policy: None,
			evidence: Vec::new(),
		}
	}

	fn envelope(
		max_depth: usize,
		may_delegate: bool,
		max_turns: Option<usize>,
	) -> AutonomyEnvelope {
		AutonomyEnvelope {
			max_depth,
			may_delegate,
			max_turns,
		}
	}

	#[test]
	fn legacy_default_does_not_cap_configured_depth() {
		assert_eq!(
			AutonomyEnvelope::default().max_depth,
			MAX_SWARM_DEPTH_CEILING
		);
		assert_eq!(AutonomyEnvelope::default().max_turns, None);
		let resolved = resolve_child_envelope(None, None, SwarmRole::ConvoyLead, 1, 6)
			.expect("configured depth is usable");
		assert_eq!(resolved.max_depth, 6);
		assert!(resolved.may_delegate);
		let legacy_json =
			serde_json::to_value(AutonomyEnvelope::default()).expect("serializable");
		let restored: AutonomyEnvelope =
			serde_json::from_value(legacy_json).expect("deserializable");
		assert_eq!(restored, AutonomyEnvelope::default());
	}

	#[test]
	fn child_cannot_amplify_depth_delegation_or_turns() {
		let parent = envelope(4, true, Some(10));
		assert!(
			validate_no_amplification(Some(&parent), Some(&envelope(5, true, Some(10))))
				.is_err()
		);
		assert!(
			validate_no_amplification(
				Some(&envelope(4, false, None)),
				Some(&envelope(3, true, None))
			)
			.is_err()
		);
		assert!(
			validate_no_amplification(Some(&parent), Some(&envelope(4, true, None))).is_err()
		);
		assert!(
			validate_no_amplification(Some(&parent), Some(&envelope(4, true, Some(11))))
				.is_err()
		);
		assert!(
			validate_no_amplification(Some(&parent), Some(&envelope(4, true, Some(9))))
				.is_ok()
		);
	}

	#[test]
	fn narrowing_is_allowed_and_leaf_roles_never_delegate() {
		let parent = envelope(8, true, Some(20));
		let requested = envelope(3, false, Some(5));
		let resolved =
			resolve_child_envelope(Some(&parent), Some(&requested), SwarmRole::RigLead, 1, 8)
				.expect("narrowing is valid");
		assert_eq!(resolved.max_depth, 3);
		assert!(!resolved.may_delegate);
		assert_eq!(resolved.max_turns, Some(5));

		let leaf = resolve_child_envelope(
			Some(&parent),
			Some(&envelope(3, true, Some(5))),
			SwarmRole::Polecat,
			1,
			8,
		)
		.expect("leaf narrowing is valid");
		assert!(!leaf.may_delegate, "leaf roles cannot gain delegation");
		let research = resolve_child_envelope(None, None, SwarmRole::Research, 1, 8)
			.expect("research is a valid leaf");
		assert!(!research.may_delegate);
		assert!(
			resolve_child_envelope(
				Some(&parent),
				Some(&requested),
				SwarmRole::ConvoyLead,
				4,
				8
			)
			.is_err(),
			"depth must not exceed effective max"
		);
	}

	#[test]
	fn config_change_cannot_amplify_an_explicit_parent() {
		let parent = envelope(3, true, None);
		let first = resolve_child_envelope(Some(&parent), None, SwarmRole::ConvoyLead, 1, 2)
			.expect("initial config");
		assert_eq!(first.max_depth, 2);
		let after_config_rise =
			resolve_child_envelope(Some(&parent), None, SwarmRole::ConvoyLead, 1, 8)
				.expect("raised config");
		assert_eq!(after_config_rise.max_depth, 3);
		assert!(
			resolve_child_envelope(
				Some(&parent),
				Some(&envelope(8, true, None)),
				SwarmRole::ConvoyLead,
				1,
				8
			)
			.is_err()
		);
	}

	#[test]
	fn legacy_task_json_defaults_fields_and_effective_contract_falls_back() {
		let original = task();
		let mut value = serde_json::to_value(&original).expect("serializable task");
		let object = value.as_object_mut().expect("task object");
		object.remove("contract");
		object.remove("autonomy");
		object.remove("evidence");
		let restored: ConvoyTask =
			serde_json::from_value(value).expect("legacy task without new fields");
		assert!(restored.contract.is_none());
		assert!(!restored.effective_contract().manual_landing);
		let legacy_contract: TaskContract =
			serde_json::from_str(r#"{"objective":"legacy","acceptance":["cargo test"]}"#)
				.expect("legacy contract without manual_landing");
		assert!(!legacy_contract.manual_landing);
		assert!(restored.autonomy.is_none());
		assert!(restored.evidence.is_empty());
		assert_eq!(
			restored.effective_contract(),
			default_task_contract("Legacy task", Some("worker_result"))
		);

		let mut explicit = task();
		explicit.contract = Some(TaskContract {
			objective: "Land the fix".into(),
			acceptance: vec!["cargo check green".into()],
			manual_landing: false,
		});
		explicit.autonomy = Some(envelope(2, false, Some(7)));
		explicit.record_evidence(EvidenceReceipt::new(
			EvidenceKind::Landed,
			"convoy-1",
			"legacy-task",
			1,
			Some(3),
			Some("loop/task-3".into()),
			Some("deadbeef".into()),
			"merged",
		));
		let json = serde_json::to_string(&explicit).expect("serializable");
		let roundtrip: ConvoyTask = serde_json::from_str(&json).expect("deserializable");
		assert_eq!(roundtrip.contract, explicit.contract);
		assert_eq!(roundtrip.autonomy, explicit.autonomy);
		assert_eq!(roundtrip.evidence, explicit.evidence);
		assert_eq!(roundtrip.effective_contract().objective, "Land the fix");
	}

	#[test]
	fn evidence_dedupes_caps_and_clips_unicode_detail() {
		let mut task = task();
		for i in 0..MAX_EVIDENCE_PER_TASK + 5 {
			task.record_evidence(EvidenceReceipt::new(
				EvidenceKind::WorkerReport,
				"convoy-1",
				"legacy-task",
				i as u64,
				None,
				Some(format!("loop/task-{i}")),
				None,
				"report",
			));
		}
		assert_eq!(task.evidence.len(), MAX_EVIDENCE_PER_TASK);
		assert_eq!(task.evidence[0].branch.as_deref(), Some("loop/task-5"));
		assert_eq!(
			task.evidence.last().expect("receipt").branch.as_deref(),
			Some("loop/task-36")
		);

		let receipt = EvidenceReceipt::new(
			EvidenceKind::WorkerReport,
			"convoy-1",
			"legacy-task",
			36,
			None,
			Some("loop/task-36".into()),
			None,
			"🦀".repeat(EVIDENCE_DETAIL_MAX_CHARS + 10),
		);
		assert_eq!(receipt.detail.chars().count(), EVIDENCE_DETAIL_MAX_CHARS);
		assert!(receipt.detail.ends_with('…'));
		assert!(receipt.recorded_at_secs > 0);
		task.record_evidence(receipt);
		assert_eq!(task.evidence.len(), MAX_EVIDENCE_PER_TASK);
		assert_eq!(
			task.evidence
				.last()
				.expect("receipt")
				.detail
				.chars()
				.count(),
			EVIDENCE_DETAIL_MAX_CHARS
		);
	}
	#[test]
	fn invalid_explicit_envelopes_and_out_of_range_config_are_rejected() {
		for invalid in [
			envelope(0, true, None),
			envelope(9, true, None),
			envelope(4, true, Some(0)),
		] {
			assert!(validate_no_amplification(None, Some(&invalid)).is_err());
		}
		let parent = envelope(6, true, None);
		assert!(
			resolve_child_envelope(Some(&parent), None, SwarmRole::ConvoyLead, 7, 8).is_err(),
			"depth beyond parent cap must fail"
		);
		let narrowed = resolve_child_envelope(None, None, SwarmRole::ConvoyLead, 1, 0)
			.expect("zero config is clamped to the safe minimum");
		assert_eq!(narrowed.max_depth, 1);
		let capped = resolve_child_envelope(None, None, SwarmRole::ConvoyLead, 1, 99)
			.expect("config is clamped to hard ceiling");
		assert_eq!(capped.max_depth, MAX_SWARM_DEPTH_CEILING);
	}

	#[test]
	fn evidence_detail_is_unicode_bounded_on_deserialization() {
		let value = serde_json::json!({
			"kind": "worker_report",
			"convoy_id": "convoy-1",
			"task_id": "legacy-task",
			"attempt": 1,
			"detail": "🦀".repeat(EVIDENCE_DETAIL_MAX_CHARS + 20),
			"recorded_at_secs": 42
		});
		let receipt: EvidenceReceipt = serde_json::from_value(value).expect("bounded receipt");
		assert_eq!(receipt.detail.chars().count(), EVIDENCE_DETAIL_MAX_CHARS);
		assert!(receipt.detail.ends_with('…'));
	}

	#[test]
	fn evidence_dedupe_key_replaces_matching_observation_only() {
		let mut task = task();
		for detail in ["first", "replacement"] {
			task.record_evidence(EvidenceReceipt::new(
				EvidenceKind::WorkerReport,
				"convoy-1",
				"legacy-task",
				3,
				None,
				Some("loop/task-3".into()),
				Some("deadbeef".into()),
				detail,
			));
		}
		assert_eq!(task.evidence.len(), 1);
		assert_eq!(task.evidence[0].detail, "replacement");

		task.record_evidence(EvidenceReceipt::new(
			EvidenceKind::Landed,
			"convoy-1",
			"legacy-task",
			3,
			None,
			Some("loop/task-3".into()),
			Some("deadbeef".into()),
			"merged",
		));
		assert_eq!(task.evidence.len(), 2);
		assert_eq!(task.evidence[1].kind, EvidenceKind::Landed);
	}
}
