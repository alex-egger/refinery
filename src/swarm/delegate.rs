//! Subagent orchestration tool allowing the main orchestrator to concurrently manage
//! and delegate tasks to fleets of subagents (code research, isolated exploration,
//! or bounded refactors) with bounded concurrency, background execution, cancellation,
//! and real-time bidirectional steering.
//!
//! Submodules:
//! - [`state`]: Task records, notifications, live counters, and the concurrency limiter.
//! - [`control`]: Idempotent cancellation and steering signals for active or queued workers.
//! - [`outcome`]: Typed worker outcomes shared by the registry and Convoy completion.
//! - [`spec`]: Subagent specs, launch preparation, and background enqueueing.
//! - [`runner`]: Concurrency-gated agent execution, retries, and late steering.
//! - [`finish`]: Exactly-once terminal record and notification state transitions.
//! - [`shutdown`]: Retained background task handles and bounded shutdown draining.
//! - [`tool`]: `DelegateTask` arguments, schema, and lifecycle dispatch.
//! - [`report`]: Human-readable result/status/enqueue formatting.

mod control;
mod finish;
mod landing;
mod outcome;
mod report;
mod runner;
mod shutdown;
mod spec;
mod state;
mod tool;

use crate::catalog::tool_pack;

pub(crate) fn compile_role_tools(
	role: &str,
	depth: usize,
	max_depth: usize,
	may_delegate: bool,
) -> &'static [&'static str] {
	let req = tool_pack::ToolPackRequest::new(role, depth, max_depth)
		.with_may_delegate(may_delegate);
	tool_pack::compile(&req).names
}

pub(crate) fn build_planned_server(
	native_tools: &[String],
	mcp_tools: &[String],
) -> rig::tool::server::ToolServerHandle {
	let dynamic_tools = if mcp_tools.is_empty() {
		Vec::new()
	} else {
		crate::mcp::select_mcp_tools(mcp_tools)
	};
	let mut server = rig::tool::server::ToolServer::new().dynamic_tools(dynamic_tools);
	for name in native_tools {
		server = tool_pack::mount_tool(server, name);
	}
	server.run()
}

#[cfg(test)]
mod tests;

/// Serializes process-wide subagent counter assertions across delegate and dispatch tests.
#[cfg(test)]
pub(crate) static COUNTER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub use control::{cancel_all_subagents, cancel_subagent, steer_subagent};
pub(crate) use outcome::WorkerOutcome;
pub(crate) use report::SubagentManifest;
pub(crate) use runner::{Brief, BriefedReport, run_briefed};
pub use shutdown::shutdown_subagents;
/// What `prepare_subagent` worked out, for the tests.
#[cfg(test)]
pub(crate) use spec::PreparedSubagentLaunch;
pub use spec::SubagentSpec;
pub(crate) use spec::{discard_unspawned_subagent, prepare_subagent, spawn_subagent};
#[cfg(test)]
pub(crate) use spec::{reset_test_launch_probe, test_drive_starts, test_spawn_calls};
pub use state::{
	SubagentNotification, SubagentRecord, active_subagent_count, completed_subagent_count,
	failed_subagent_count, get_subagent_record, list_subagent_records, queued_subagent_count,
	subscribe_subagent_events,
};
pub use tool::{DelegateTask, DelegateTaskArgs};
