//! Context & Tool Exposure Compiler: pure policy intersection, MCP narrowing, and plan generation.
//!
//! Enforces the following core invariants:
//! 1. Native tool narrowing can ONLY intersect the role/depth/delegation-compiled CompiledToolPack.
//!    It can never add permissions or elevate read-only roles to mutating tools.
//! 2. Per-task MCP selectors can ONLY narrow/select within the configured `worker_mcp_ceiling`
//!    and the live shared MCP catalog. By default the ceiling is empty, preserving existing
//!    subagent behavior.
//! 3. Nested/child tasks can NEVER amplify permissions beyond their parent's active tool policy.
//! 4. Active tools per-turn updates are intersection-only; budget soft-landing narrows to empty.
//! 5. Omitted policies preserve legacy defaults with full backwards-compatibility.

use rig::tool::server::ToolServerHandle;

use crate::delegate::{build_planned_server, compile_role_tools};
use refinery_mcp::select_mcp_tool_names;
use refinery_toolpack::profiles;

pub use refinery_tools::workspace::policy::TaskToolPolicy;

/// Fully compiled, deterministic exposure plan for a subagent task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolExposurePlan {
	/// Effective native tool names permitted for this task in deterministic ToolPack order.
	pub native_tools: Vec<String>,
	/// Effective MCP tool names permitted for this task in deterministic catalog order.
	pub mcp_tools: Vec<String>,
}

impl ToolExposurePlan {
	/// Combined list of active tool names (native + MCP) for per-turn enforcement.
	pub fn active_tools(&self) -> Vec<String> {
		let mut list = self.native_tools.clone();
		for mcp in &self.mcp_tools {
			if !list.contains(mcp) {
				list.push(mcp.clone());
			}
		}
		list
	}

	/// Build a running `ToolServerHandle` with all planned native and MCP dynamic tools mounted.
	pub fn build_server(&self) -> ToolServerHandle {
		build_planned_server(&self.native_tools, &self.mcp_tools)
	}
}

/// Compile a deterministic [`ToolExposurePlan`].
///
/// 1. Native tools: starts from the role's compiled CompiledToolPack. If `policy.native_tools`
///    is specified, it strictly intersects `pack.names`. Order is preserved from `pack.names`.
/// 2. MCP tools: starts from `worker_mcp_ceiling` resolved against the shared catalog. If
///    `policy.mcp_tools` is specified, it strictly intersects the ceiling-resolved tools.
pub fn compile_exposure_plan(
	role: &str,
	depth: usize,
	max_depth: usize,
	may_delegate: bool,
	policy: Option<&TaskToolPolicy>,
	worker_mcp_ceiling: &[String],
) -> ToolExposurePlan {
	let pack_names = compile_role_tools(role, depth, max_depth, may_delegate);

	let native_tools: Vec<String> = match policy.and_then(|p| p.native_tools.as_ref()) {
		Some(requested) => pack_names
			.iter()
			.filter(|&&name| requested.iter().any(|r| r == name))
			.map(|&s| s.to_string())
			.collect(),
		None => pack_names.iter().map(|&s| s.to_string()).collect(),
	};

	let mcp_tools: Vec<String> = if worker_mcp_ceiling.is_empty() {
		Vec::new()
	} else {
		let ceiling_tools = select_mcp_tool_names(worker_mcp_ceiling);
		match policy.and_then(|p| p.mcp_tools.as_ref()) {
			Some(selectors) if !selectors.is_empty() => {
				let requested_tools = select_mcp_tool_names(selectors);
				requested_tools
					.into_iter()
					.filter(|tool| ceiling_tools.contains(tool))
					.collect()
			}
			_ => Vec::new(),
		}
	};

	ToolExposurePlan {
		// The last word is the run's own: what a lab run switched out is offered nowhere, so
		// the subtraction is the final step of the worker list.
		native_tools: refinery_toolpack::switches::apply(native_tools),
		mcp_tools,
	}
}

/// Apply the model capability ceiling after the existing role/depth/MCP plan.
pub fn compile_exposure_plan_for_model(
	role: &str,
	depth: usize,
	max_depth: usize,
	may_delegate: bool,
	policy: Option<&TaskToolPolicy>,
	worker_mcp_ceiling: &[String],
	model: &refinery_base::ModelSpec,
) -> ToolExposurePlan {
	let mut plan = compile_exposure_plan(
		role,
		depth,
		max_depth,
		may_delegate,
		policy,
		worker_mcp_ceiling,
	);
	plan.native_tools =
		profiles::filter_model_tools(model, plan.native_tools.iter().map(String::as_str));
	plan
}

/// Narrow a child policy against an inherited parent policy.
///
/// Invariants:
/// - A child can NEVER widen permissions that the parent explicitly narrowed.
/// - If parent narrowed native tools and child specifies `None`, child inherits parent's narrowing.
/// - If parent narrowed native tools and child specifies a list, child gets the intersection.
/// - If parent had no MCP tools (`None` or empty), child cannot gain MCP tools.
/// - If parent narrowed MCP tools, child can only select an intersection of parent's allowed MCP.
pub fn narrow_child_policy(
	parent: Option<&TaskToolPolicy>,
	child: Option<TaskToolPolicy>,
) -> Option<TaskToolPolicy> {
	let Some(parent) = parent else {
		return child.map(TaskToolPolicy::sanitized);
	};

	let child = child.unwrap_or_default().sanitized();

	let native_tools = match (&parent.native_tools, child.native_tools) {
		(Some(p_native), Some(c_native)) => {
			let intersected: Vec<String> = c_native
				.into_iter()
				.filter(|t| p_native.contains(t))
				.collect();
			Some(intersected)
		}
		(Some(p_native), None) => Some(p_native.clone()),
		(None, c_native) => c_native,
	};

	let mcp_tools = match (&parent.mcp_tools, child.mcp_tools) {
		(Some(p_mcp), Some(c_mcp)) => {
			let intersected: Vec<String> =
				c_mcp.into_iter().filter(|t| p_mcp.contains(t)).collect();
			Some(intersected)
		}
		(Some(_), None) => None,
		(None, _) => None, // Parent had no MCP tools; child cannot amplify.
	};

	if native_tools.is_none() && mcp_tools.is_none() {
		None
	} else {
		Some(TaskToolPolicy {
			native_tools,
			mcp_tools,
		})
	}
}

#[cfg(test)]
mod tests;
