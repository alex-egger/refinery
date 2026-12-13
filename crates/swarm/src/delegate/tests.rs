//! Tests for subagent specs, registry/control plumbing, launch preparation, and tool schema.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::FutureExt;
use rig::tool::{Tool, ToolContext};
use serde_json::json;
use tokio::sync::{mpsc, watch};

use crate::{
	contract::AutonomyEnvelope, tool_exposure::TaskToolPolicy, worktree::TaskWorktree,
};
use refinery_base::{ModelSpec, TurnUsageSummary};
use refinery_base::{SwarmConfig, SwarmRole};
use refinery_budget::{BudgetConfig, DEFAULT_SUBAGENT_MAX_TURNS, SharedBudget};
use refinery_tools::{
	session::{SessionScope, with_session_scope},
	workspace::{
		SwarmTaskContext, WORKSPACE_ROOT, current_interactive_session,
		with_interactive_session, with_task_workspace,
	},
};

use super::control::{SUBAGENT_HANDLES, SubagentControlHandle};
use super::finish::finish_subagent;
use super::shutdown::{SUBAGENT_TASKS, shutdown_subagents, track_background_task};
use super::spec::{
	discard_unspawned_subagent, prepare_subagent, prepare_subagent_launch,
	resolve_subagent_model, resolve_subagent_usage_limits, test_spawn_calls,
	use_auto_worktree,
};
use super::state::{
	ACTIVE_SUBAGENTS, NEXT_TASK_ID, QUEUED_SUBAGENTS, SUBAGENT_EVENT_TX, SUBAGENT_RECORDS,
	interactive_session_for_task, session_subagent_counts,
	terminal_background_ids_for_session,
};

use super::COUNTER_TEST_LOCK;
use super::{
	DelegateTask, DelegateTaskArgs, SubagentNotification, SubagentRecord, SubagentSpec,
	WorkerOutcome,
};
use super::{
	active_subagent_count, cancel_all_subagents, cancel_subagent, completed_subagent_count,
	failed_subagent_count, get_subagent_record, list_subagent_records, queued_subagent_count,
	steer_subagent, subscribe_subagent_events,
};

fn make_record(id: usize, status: &str) -> SubagentRecord {
	SubagentRecord {
		id,
		role: "research".to_string(),
		model: "cheap".to_string(),
		prompt: "counter test".to_string(),
		status: status.to_string(),
		max_turns: DEFAULT_SUBAGENT_MAX_TURNS,
		..Default::default()
	}
}

fn drop_record(id: usize) {
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.retain(|r| r.id != id);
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

#[cfg(test)]
mod lazy_mcp_request_tests;

#[cfg(test)]
mod skills_tests;

mod control;
mod finish;
mod launch;
mod registry;
mod schema;
mod spec;
