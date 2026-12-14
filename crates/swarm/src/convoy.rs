//! No external database: Git branches and commits hold code state, while a versioned JSON
//! snapshot under `<git-common-dir>/loop/convoys.json` holds Convoy DAG state and escalations.
//! The write guard persists every mutation atomically before it becomes visible in memory.
//! ConvoyStore coordinates dependency waves (`depends_on`), file-scope overlap serialization
//! (`touch_paths`), upstream artifact summaries, and structured subagent escalations.

mod escalations;
mod ops;
mod prompt;
pub(super) mod state;
mod types;
mod validation;

pub use escalations::{
	EscalationInput, list_escalations, record_assignment_escalation, record_escalation,
	record_escalation_checked, resolve_escalation,
};
pub use ops::{
	claim_ready_wave, collect_refinery_candidates, convoy_paused, create_convoy,
	current_assignment_task, get_convoy, list_convoys, set_convoy_paused,
	update_current_assignment_task, update_current_convoy_task,
};
/// Unchecked task writes and the reason one is refused, for the tests.
#[cfg(test)]
pub use ops::{current_convoy_task, try_update_convoy_task, update_convoy_task};
pub use prompt::compose_convoy_task_prompt;
#[cfg(test)]
pub use types::ConvoyUpdateRejected;
pub use types::{
	Convoy, ConvoyAssignment, ConvoyTask, ConvoyTaskHistory, ConvoyTaskSpec, ConvoyTaskStatus,
	EscalationRecord, MAX_RECORDED_GROUPS, ProcessGroupRecord, TaskFeedbackKind,
};
pub use validation::{touch_paths_overlap, validate_convoy_specs};

#[cfg(test)]
mod tests;
