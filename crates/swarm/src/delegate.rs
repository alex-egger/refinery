//! Subagent orchestration tool allowing the main orchestrator to concurrently manage
//! and delegate tasks to fleets of subagents (code research, isolated exploration,
//! or bounded refactors) with bounded concurrency, background execution, cancellation,
//! and real-time bidirectional steering.
//!
//! Submodules:
//! - `state`: Task records, notifications, live counters, and the concurrency limiter.
//! - `control`: Idempotent cancellation and steering signals for active or queued workers.
//! - `outcome`: Typed worker outcomes shared by the registry and Convoy completion.
//! - `spec`: Subagent specs, launch preparation, and background enqueueing.
//! - `runner`: Concurrency-gated agent execution, retries, and late steering.
//! - `finish`: Exactly-once terminal record and notification state transitions.
//! - `shutdown`: Retained background task handles and bounded shutdown draining.
//! - `tool`: `DelegateTask` arguments, schema, and lifecycle dispatch.
//! - `report`: Human-readable result/status/enqueue formatting.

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

use refinery_toolpack::tool_pack;

pub fn compile_role_tools(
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
	// A test comes here with no registry built before it.
	#[cfg(test)]
	test_mounting::arm();
	let dynamic_tools = if mcp_tools.is_empty() {
		Vec::new()
	} else {
		refinery_mcp::select_mcp_tools(mcp_tools)
	};
	let mut server = rig::tool::server::ToolServer::new().dynamic_tools(dynamic_tools);
	for name in native_tools {
		server = refinery_toolpack::mounting::mount(server, name);
	}
	server.run()
}

/// A fresh server with the pack of `role` at `depth` of `max_depth` on it, in the pack's order
/// and with no MCP tool: what a specialist at that depth is given. For the tests.
#[cfg(test)]
pub(crate) fn pack_server(
	role: &str,
	depth: usize,
	max_depth: usize,
) -> rig::tool::server::ToolServerHandle {
	let names: Vec<String> = compile_role_tools(role, depth, max_depth, false)
		.iter()
		.map(|name| name.to_string())
		.collect();
	build_planned_server(&names, &[])
}

/// The swarm's own way with a name, for its tests, which build servers with no registry built
/// behind them: its four tools and the `skill` tool by their type, and anything else from the
/// built-in mounting. A registry, where an agent builds one, is given before the first server
/// and answers for every name, so it is never asked of that.
#[cfg(test)]
mod test_mounting {
	use std::sync::Arc;

	use refinery_toolpack::mounting::{ToolMounting, builtin, builtin::ABOVE_TOOL_NAMES};
	use rig::tool::server::ToolServer;

	use crate::{
		EscalateBlocker, board::AskWorker, board::BoardTool, board::Post,
		delegate::DelegateTask, host_patch::CommitHostPatch, orchestrate::SwarmOrchestrate,
	};

	struct Local;

	impl ToolMounting for Local {
		fn mount(&self, server: ToolServer, name: &str) -> ToolServer {
			if name == <DelegateTask as rig::tool::Tool>::NAME {
				return server.tool(DelegateTask);
			}
			if name == <SwarmOrchestrate as rig::tool::Tool>::NAME {
				return server.tool(SwarmOrchestrate);
			}
			if name == <EscalateBlocker as rig::tool::Tool>::NAME {
				return server.tool(EscalateBlocker);
			}
			if name == <CommitHostPatch as rig::tool::Tool>::NAME {
				return server.tool(CommitHostPatch);
			}
			if name == <refinery_skills::SkillTool as rig::tool::Tool>::NAME {
				return server.tool(refinery_skills::SkillTool);
			}
			if name == <Post as rig::tool::Tool>::NAME {
				return server.tool(Post);
			}
			if name == <BoardTool as rig::tool::Tool>::NAME {
				return server.tool(BoardTool);
			}
			if name == <AskWorker as rig::tool::Tool>::NAME {
				return server.tool(AskWorker);
			}
			builtin::mount_tool(server, name)
		}
	}

	/// Say where a name is mounted from, once: a test comes here with no registry built before it.
	pub(super) fn arm() {
		refinery_toolpack::mounting::install(Arc::new(Local));
	}

	/// Every tool on the registry's list but `decide`, which only the registry can see, mounts
	/// here: a specialist's pack names them, and a test that builds one is never short of them.
	#[test]
	fn every_tool_of_ours_on_the_registrys_list_mounts_here() {
		arm();
		for name in ABOVE_TOOL_NAMES.iter().filter(|name| **name != "decide") {
			let held = Local
				.mount(ToolServer::new(), name)
				.run()
				.snapshot()
				.names()
				.any(|held| held == *name);
			assert!(held, "{name}");
		}
	}
}

#[cfg(test)]
mod tests;

/// Serializes process-wide subagent counter assertions across delegate and dispatch tests.
#[cfg(test)]
pub(crate) static COUNTER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub use control::{cancel_all_subagents, cancel_subagent, steer_subagent};
pub(crate) use outcome::WorkerOutcome;
pub use report::SubagentManifest;
pub use runner::{Brief, BriefedReport, run_briefed};
pub use shutdown::shutdown_subagents;
/// What `prepare_subagent` worked out, for the tests.
#[cfg(test)]
pub(crate) use spec::PreparedSubagentLaunch;
pub use spec::SubagentSpec;
pub(crate) use spec::{discard_unspawned_subagent, prepare_subagent, spawn_subagent};
#[cfg(test)]
pub(crate) use spec::{reset_test_launch_probe, test_drive_starts, test_spawn_calls};
/// The registry, for the tests of the crates' own modules that install a record and take it
/// back out.
#[cfg(test)]
pub(crate) use state::SUBAGENT_RECORDS;
pub use state::{
	SubagentNotification, SubagentRecord, active_subagent_count, completed_subagent_count,
	failed_subagent_count, get_subagent_record, list_subagent_records, queued_subagent_count,
	subscribe_subagent_events,
};
pub use tool::{DelegateTask, DelegateTaskArgs};
