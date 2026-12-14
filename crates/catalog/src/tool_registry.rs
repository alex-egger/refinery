//! The running [`ToolRegistry`]: its MCP child connections and lifecycle, the workspace
//! status helpers the UI reads, and the test-only subagent tool servers.

use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
use rig::tool::server::ToolServer;
use rig::tool::{DynamicTool, rmcp::McpConnection, server::ToolServerHandle};
use tokio::sync::mpsc;

#[cfg(test)]
use super::mount_tool;
use super::root_tool_server;
use refinery_base::ModelSpec;
use refinery_base::Result;
use refinery_mcp::{
	McpBootEvent, McpHub, McpServerSpec, clear_shared_mcp_catalog, publish_shared_mcp_catalog,
	sanitize_id,
};
use refinery_toolpack::root_set::root_allowed_tool_names_for_model;
#[cfg(test)]
use refinery_toolpack::{CompiledToolPack, tool_pack};
use refinery_tools::workspace;

/// Short workspace directory label for UI banners.
pub fn workspace_display_name() -> String {
	workspace::WORKSPACE_ROOT
		.file_name()
		.and_then(|n| n.to_str())
		.map(str::to_string)
		.unwrap_or_else(|| workspace::WORKSPACE_ROOT.display().to_string())
}

/// Count of modified build files currently awaiting `cargo_check` + `cargo_test` verification.
pub fn workspace_unverified_count() -> usize {
	workspace::WORKSPACE_VERIFY.unverified_count()
}

/// Snapshot `(dirty_files, check_passed, test_passed)` if build verification is pending.
pub fn workspace_pending_verification() -> Option<(Vec<String>, bool, bool)> {
	workspace::WORKSPACE_VERIFY.pending_summary()
}

/// Owns the running [`ToolServerHandle`] along with active external MCP child connections.
pub struct ToolRegistry {
	pub server: ToolServerHandle,
	/// Connected `(server_name, tool_count)` MCP servers.
	pub mcp_connected: Vec<(String, usize)>,
	pub warnings: Vec<String>,
	/// Retains active MCP child-process connections for the lifetime of the registry.
	pub(super) clients: BTreeMap<String, McpConnection>,
	pub(super) mcp_specs: Vec<McpServerSpec>,
	pub(super) mcp_tools_by_server: BTreeMap<String, Vec<DynamicTool>>,
}

#[derive(Debug)]
pub struct McpDiscoverySummary {
	pub attempted: usize,
	pub connected: usize,
	pub tools: usize,
}

/// What [`ToolRegistry::forget_mcp`] did.
#[derive(Debug)]
pub struct McpOffSummary {
	pub stopped: Vec<String>,
	pub stalled: Vec<String>,
}

impl ToolRegistry {
	/// Connect `mcp_specs` concurrently (streaming optional boot events) and mount all tools.
	pub fn new_with_progress<'a>(
		mcp_specs: &'a [McpServerSpec],
		progress_tx: Option<mpsc::UnboundedSender<McpBootEvent>>,
	) -> refinery_base::BoxedFuture<'a, Result<Self>> {
		std::boxed::Box::pin(Self::new_with_progress_chain(mcp_specs, progress_tx))
	}

	async fn new_with_progress_chain(
		mcp_specs: &[McpServerSpec],
		progress_tx: Option<mpsc::UnboundedSender<McpBootEvent>>,
	) -> Result<Self> {
		let McpHub {
			tools,
			tools_by_server,
			connected,
			warnings,
			clients,
			..
		} = McpHub::connect(mcp_specs, progress_tx).await;
		let server = root_tool_server(tools);

		Ok(Self {
			server,
			mcp_connected: connected,
			warnings,
			clients,
			mcp_specs: mcp_specs.to_vec(),
			mcp_tools_by_server: tools_by_server,
		})
	}
	/// Construct the native-only registry for lazy MCP mode without spawning any process.
	pub fn new_lazy(mcp_specs: &[McpServerSpec]) -> Self {
		clear_shared_mcp_catalog();
		Self {
			server: root_tool_server(Vec::new()),
			mcp_connected: Vec::new(),
			warnings: Vec::new(),
			clients: BTreeMap::new(),
			mcp_specs: mcp_specs.to_vec(),
			mcp_tools_by_server: BTreeMap::new(),
		}
	}

	/// Discover configured servers incrementally. Existing connections are reused and failed
	/// servers remain retryable. No schemas are published until the full merged catalog is ready.
	pub fn discover_mcp<'a>(
		&'a mut self,
		target: &'a str,
	) -> refinery_base::BoxedFuture<'a, Result<McpDiscoverySummary>> {
		std::boxed::Box::pin(self.discover_mcp_chain(target))
	}

	async fn discover_mcp_chain(&mut self, target: &str) -> Result<McpDiscoverySummary> {
		let target = target.trim();
		let all = target.is_empty() || matches!(target, "*" | "all");
		let target_id = sanitize_id(target);
		let matches = |spec: &McpServerSpec| all || sanitize_id(&spec.name) == target_id;
		if !all && !self.mcp_specs.iter().any(&matches) {
			return Err(format!(
				"unknown MCP server '{target}'; use /mcp discover * or check mcp_servers configuration"
			)
			.into());
		}
		// A server the run holds is answered with the question the session asks, not with a
		// spawn attempt the hub would then refuse: the user is told what the project's file
		// wants to run and how to allow it.
		if !all
			&& let Some(spec) = self
				.mcp_specs
				.iter()
				.find(|spec| matches(spec) && refinery_mcp::hold::needs_approval(spec))
		{
			return Err(refinery_mcp::hold::question(spec).into());
		}

		let selected = self
			.mcp_specs
			.iter()
			.filter(|spec| matches(spec))
			.filter(|spec| !spec.disabled)
			// Held ones are left where they are, so the summary counts what could be attempted.
			.filter(|spec| !refinery_mcp::hold::needs_approval(spec))
			.filter(|spec| {
				!self
					.mcp_tools_by_server
					.contains_key(&sanitize_id(&spec.name))
			})
			.cloned()
			.collect::<Vec<_>>();
		let attempted = selected.len();
		let McpHub {
			connected,
			warnings,
			clients,
			tools_by_server,
			..
		} = McpHub::connect_unpublished(&selected).await;
		self.mcp_connected.extend(connected);
		self.mcp_connected.sort_by(|(a, _), (b, _)| a.cmp(b));
		self.mcp_connected.dedup_by(|a, b| a.0 == b.0);
		self.warnings.extend(warnings);
		self.clients.extend(clients);
		self.mcp_tools_by_server.extend(tools_by_server);
		publish_shared_mcp_catalog(&self.mcp_tools_by_server);

		Ok(McpDiscoverySummary {
			attempted,
			connected: self.mcp_connected.len(),
			tools: self.mcp_tools_by_server.values().map(Vec::len).sum(),
		})
	}

	/// Configured servers that are not connected right now, by name, sorted.
	pub fn mcp_stopped(&self) -> Vec<String> {
		let mut names = self
			.mcp_specs
			.iter()
			.filter(|spec| !spec.disabled)
			.filter(|spec| {
				!self
					.mcp_connected
					.iter()
					.any(|(name, _)| sanitize_id(name) == sanitize_id(&spec.name))
			})
			.map(|spec| spec.name.to_string())
			.collect::<Vec<_>>();
		names.sort();
		names.dedup();
		names
	}

	/// Disconnect `target` servers and drop their tools. A later [`Self::discover_mcp`] brings
	/// them back. Nothing waits on an unresponsive child: it is reported instead.
	pub fn forget_mcp<'a>(
		&'a mut self,
		target: &'a str,
	) -> refinery_base::BoxedFuture<'a, Result<McpOffSummary>> {
		std::boxed::Box::pin(self.forget_mcp_chain(target))
	}

	async fn forget_mcp_chain(&mut self, target: &str) -> Result<McpOffSummary> {
		let target = target.trim();
		let all = target.is_empty() || matches!(target, "*" | "all");
		let target_id = sanitize_id(target);
		let stops = |name: &str| all || sanitize_id(name) == target_id;
		if !self.mcp_connected.iter().any(|(name, _)| stops(name)) {
			return Err(format!("MCP server '{target}' is not connected").into());
		}

		let stopped = self
			.mcp_connected
			.iter()
			.filter(|(name, _)| stops(name))
			.map(|(name, _)| name.clone())
			.collect::<Vec<_>>();
		let ids: BTreeSet<String> = stopped.iter().map(|name| sanitize_id(name)).collect();
		let (gone, kept) = std::mem::take(&mut self.clients)
			.into_iter()
			.partition(|(id, _)| ids.contains(id));
		self.clients = kept;
		self.mcp_tools_by_server.retain(|id, _| !ids.contains(id));
		self.mcp_connected
			.retain(|(name, _)| !ids.contains(&sanitize_id(name)));
		publish_shared_mcp_catalog(&self.mcp_tools_by_server);

		Ok(McpOffSummary {
			stopped,
			stalled: McpHub::shutdown_clients(gone).await,
		})
	}

	/// Rebuild root schemas from the latest discovered catalog at a turn boundary.
	pub fn rebuild_root_server(&mut self) {
		let tools = self
			.mcp_tools_by_server
			.values()
			.flatten()
			.cloned()
			.collect();
		self.server = root_tool_server(tools);
	}

	/// Names visible to the root model after mode and model ceilings are applied.
	pub fn active_tool_names(&self, model: &ModelSpec) -> Vec<String> {
		let swarm = refinery_base::swarm_config_snapshot();
		let mcp = refinery_mcp::root_mcp_exposure();
		root_allowed_tool_names_for_model(swarm.mode, &swarm, &mcp, model)
	}

	/// Gracefully close all connected MCP child servers with a bounded concurrent deadline.
	pub fn shutdown<'a>(&'a mut self) -> refinery_base::BoxedFuture<'a, Vec<String>> {
		std::boxed::Box::pin(self.shutdown_chain())
	}

	async fn shutdown_chain(&mut self) -> Vec<String> {
		let stalled = McpHub::shutdown_clients(std::mem::take(&mut self.clients)).await;
		self.mcp_connected.clear();
		self.mcp_tools_by_server.clear();
		clear_shared_mcp_catalog();
		stalled
	}
}

#[cfg(test)]
/// Construct a role-scoped, recursion-free [`ToolServerHandle`] for child subagents.
///
/// Routing is driven by [`SwarmRole`] predicates so canonical names and every
/// alias share the same tool sandbox. The caller's task-local swarm depth and
/// frozen launch envelope both participate in the gate: a lead at `depth ==
/// max_depth`, or a lead whose envelope forbids delegation, is demoted to the
/// read-only research sandbox (with escalation). Root/Mayor calls have no task
/// context and stay allowed.
pub(crate) fn build_subagent_tool_server(role: &str) -> ToolServerHandle {
	let Some(ctx) = workspace::current_task_context() else {
		return build_subagent_tool_server_at(role, 0, 1);
	};
	let may_delegate = ctx.autonomy.is_none_or(|envelope| envelope.may_delegate);
	let request = tool_pack::ToolPackRequest::new(role, ctx.depth, ctx.max_depth)
		.with_may_delegate(may_delegate);
	server_for(&tool_pack::compile(&request))
}

/// A fresh server with the pack's native tools mounted on it, in the pack's order.
#[cfg(test)]
fn server_for(pack: &CompiledToolPack) -> ToolServerHandle {
	let mut server = ToolServer::new();
	for name in pack.names {
		server = mount_tool(server, name);
	}
	server.run()
}

#[cfg(test)]
/// Build the child tool sandbox for an explicit `(depth, max_depth)` pair.
///
/// The depth policy lives in the deterministic compiler, so both the
/// task-local wrapper and tests assert the same routing rules without
/// depending on ambient task state. Kept as a legacy compatibility wrapper:
/// callers without a task context keep the default delegation policy.
pub(crate) fn build_subagent_tool_server_at(
	role: &str,
	depth: usize,
	max_depth: usize,
) -> ToolServerHandle {
	let request = tool_pack::ToolPackRequest::new(role, depth, max_depth);
	server_for(&tool_pack::compile(&request))
}
