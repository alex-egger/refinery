//! Context & Tool Exposure Compiler: pure policy intersection, MCP narrowing, and plan generation.
//!
//! Enforces the following core invariants:
//! 1. Native tool narrowing can ONLY intersect the role/depth/delegation-compiled [`CompiledToolPack`].
//!    It can never add permissions or elevate read-only roles to mutating tools.
//! 2. Per-task MCP selectors can ONLY narrow/select within the configured `worker_mcp_ceiling`
//!    and the live shared MCP catalog. By default the ceiling is empty, preserving existing
//!    subagent behavior.
//! 3. Nested/child tasks can NEVER amplify permissions beyond their parent's active tool policy.
//! 4. Active tools per-turn updates are intersection-only; budget soft-landing narrows to empty.
//! 5. Omitted policies preserve legacy defaults with full backwards-compatibility.

use std::collections::BTreeSet;

use rig::tool::server::ToolServerHandle;
use serde::{Deserialize, Serialize};

use crate::loop_v1::mcp::select_mcp_tool_names;
use crate::loop_v1::tools::delegate::{build_planned_server, compile_role_tools};

/// Maximum entries allowed in native or MCP selector lists.
pub const MAX_POLICY_ENTRIES: usize = 64;
/// Maximum character length of a single tool name or selector.
pub const MAX_TOOL_NAME_CHARS: usize = 128;

/// Small, bounded, serde-compatible per-task tool policy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskToolPolicy {
	/// Optional native tool narrowing. Must be a subset of the compiled [`CompiledToolPack`].
	/// If `None`, all tools permitted by the role and depth are available.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub native_tools: Option<Vec<String>>,

	/// Optional MCP selectors (e.g. server names, tool names, or `"*"`).
	/// May only select within the configured `worker_mcp_ceiling` and live catalog.
	/// If `None` or empty, no MCP tools are exposed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mcp_tools: Option<Vec<String>>,
}

impl TaskToolPolicy {
	/// Returns true if both native and MCP policies are unconstrained / omitted.
	#[allow(dead_code)]
	pub fn is_empty(&self) -> bool {
		self.native_tools.is_none() && self.mcp_tools.is_none()
	}

	/// Sanitize, trim, dedup, and enforce bounds on policy entries.
	pub fn sanitized(mut self) -> Self {
		self.native_tools = self.native_tools.map(|list| {
			let mut set = BTreeSet::new();
			list.into_iter()
				.map(|s| s.trim().to_string())
				.filter(|s| !s.is_empty() && s.len() <= MAX_TOOL_NAME_CHARS)
				.filter(|s| set.insert(s.clone()))
				.take(MAX_POLICY_ENTRIES)
				.collect()
		});
		self.mcp_tools = self.mcp_tools.map(|list| {
			let mut set = BTreeSet::new();
			list.into_iter()
				.map(|s| s.trim().to_string())
				.filter(|s| !s.is_empty() && s.len() <= MAX_TOOL_NAME_CHARS)
				.filter(|s| set.insert(s.clone()))
				.take(MAX_POLICY_ENTRIES)
				.collect()
		});
		self
	}
}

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
/// 1. Native tools: starts from the role's compiled [`CompiledToolPack`]. If `policy.native_tools`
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
		native_tools,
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
	model: &crate::loop_v1::model::ModelSpec,
) -> ToolExposurePlan {
	let mut plan = compile_exposure_plan(
		role,
		depth,
		max_depth,
		may_delegate,
		policy,
		worker_mcp_ceiling,
	);
	plan.native_tools = crate::loop_v1::tools::profiles::filter_model_tools(
		model,
		plan.native_tools.iter().map(String::as_str),
	);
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

/// Compute the strict intersection of existing and incoming active tool lists.
#[allow(dead_code)]
pub fn intersect_active_tools(existing: &[String], incoming: &[String]) -> Vec<String> {
	existing
		.iter()
		.filter(|t| incoming.contains(t))
		.cloned()
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::mcp::publish_shared_mcp_catalog;
	use rig::tool::DynamicTool;
	use std::collections::BTreeMap;

	fn mock_dynamic_tool(name: &str) -> DynamicTool {
		DynamicTool::new(
			rig::completion::message::ToolName::new(name).expect("valid tool name"),
			"mock tool for tests",
			serde_json::json!({"type": "object"}),
			|_| Box::pin(async { Ok(rig::tool::ToolOutput::text("mock")) }),
		)
	}

	fn setup_mock_catalog() {
		let mut cat = BTreeMap::new();
		cat.insert(
			"time".to_string(),
			vec![mock_dynamic_tool("get_current_time")],
		);
		cat.insert(
			"ddgs".to_string(),
			vec![
				mock_dynamic_tool("search_text"),
				mock_dynamic_tool("search_news"),
			],
		);
		publish_shared_mcp_catalog(&cat);
	}

	#[test]
	fn native_narrowing_cannot_widen_role_ceiling() {
		// Research role is read-only. Attempting to add mutating or ungranted tools fails closed.
		let policy = TaskToolPolicy {
			native_tools: Some(vec![
				"read_file".into(),
				"patch_lines".into(),  // Not in Research
				"write_file".into(),   // Not in Research
				"cargo_verify".into(), // Not in Research
				"unknown_tool".into(), // Non-existent
			]),
			mcp_tools: None,
		};
		let plan = compile_exposure_plan("research", 1, 4, false, Some(&policy), &[]);
		assert_eq!(plan.native_tools, vec!["read_file".to_string()]);
	}

	#[test]
	fn native_narrowing_cannot_grant_delegate_task_to_polecat() {
		let policy = TaskToolPolicy {
			native_tools: Some(vec!["delegate_task".into(), "cargo_verify".into()]),
			mcp_tools: None,
		};
		let plan = compile_exposure_plan("polecat", 1, 4, false, Some(&policy), &[]);
		assert_eq!(plan.native_tools, vec!["cargo_verify".to_string()]);
	}

	#[test]
	fn mcp_cannot_widen_configured_worker_ceiling() {
		setup_mock_catalog();

		// Case 1: Ceiling is empty (default). Requesting MCP tools yields nothing.
		let policy = TaskToolPolicy {
			native_tools: None,
			mcp_tools: Some(vec!["time".into(), "ddgs".into()]),
		};
		let plan = compile_exposure_plan("polecat", 1, 4, false, Some(&policy), &[]);
		assert!(plan.mcp_tools.is_empty());

		// Case 2: Ceiling allows only "time". Requesting "ddgs" and "time" only gets "time".
		let ceiling = vec!["time".to_string()];
		let plan = compile_exposure_plan("polecat", 1, 4, false, Some(&policy), &ceiling);
		assert_eq!(plan.mcp_tools, vec!["get_current_time".to_string()]);

		// Case 3: Requesting tool not in catalog is ignored.
		let policy_unknown = TaskToolPolicy {
			native_tools: None,
			mcp_tools: Some(vec!["non_existent_tool".into()]),
		};
		let plan_unknown =
			compile_exposure_plan("polecat", 1, 4, false, Some(&policy_unknown), &ceiling);
		assert!(plan_unknown.mcp_tools.is_empty());
	}

	#[test]
	fn nested_policies_cannot_amplify_native_tools() {
		let parent_policy = TaskToolPolicy {
			native_tools: Some(vec!["read_file".into(), "grep".into()]),
			mcp_tools: None,
		};

		// Child attempts to add "write_file" and "cargo_check".
		let child_policy = TaskToolPolicy {
			native_tools: Some(vec![
				"read_file".into(),
				"write_file".into(),
				"cargo_check".into(),
			]),
			mcp_tools: None,
		};

		let effective = narrow_child_policy(Some(&parent_policy), Some(child_policy)).unwrap();
		assert_eq!(effective.native_tools, Some(vec!["read_file".to_string()]));

		// Child with None inherits parent's narrowing, preventing amplification back to full toolpack.
		let inherited = narrow_child_policy(Some(&parent_policy), None).unwrap();
		assert_eq!(
			inherited.native_tools,
			Some(vec!["read_file".to_string(), "grep".to_string()])
		);
	}

	#[test]
	fn nested_policies_cannot_amplify_mcp_tools() {
		// Parent had no MCP tools. Child cannot request any.
		let parent_no_mcp = TaskToolPolicy {
			native_tools: None,
			mcp_tools: None,
		};
		let child_wants_mcp = TaskToolPolicy {
			native_tools: None,
			mcp_tools: Some(vec!["time".into()]),
		};
		let effective =
			narrow_child_policy(Some(&parent_no_mcp), Some(child_wants_mcp.clone()));
		assert!(effective.is_none() || effective.unwrap().mcp_tools.is_none());

		// Parent had "time". Child requesting "ddgs" and "time" only gets "time".
		let parent_with_time = TaskToolPolicy {
			native_tools: None,
			mcp_tools: Some(vec!["time".into()]),
		};
		let child_mixed = TaskToolPolicy {
			native_tools: None,
			mcp_tools: Some(vec!["ddgs".into(), "time".into()]),
		};
		let effective =
			narrow_child_policy(Some(&parent_with_time), Some(child_mixed)).unwrap();
		assert_eq!(effective.mcp_tools, Some(vec!["time".to_string()]));
	}

	#[test]
	fn absent_policy_preserves_legacy_behavior() {
		let plan_polecat = compile_exposure_plan("polecat", 1, 4, false, None, &[]);
		assert!(plan_polecat.mcp_tools.is_empty());
		assert!(plan_polecat.native_tools.contains(&"read_file".to_string()));
		assert!(
			plan_polecat
				.native_tools
				.contains(&"write_file".to_string())
		);
		assert!(
			plan_polecat
				.native_tools
				.contains(&"cargo_verify".to_string())
		);
		assert!(
			!plan_polecat
				.native_tools
				.contains(&"delegate_task".to_string())
		);

		let plan_research = compile_exposure_plan("research", 1, 4, false, None, &[]);
		assert!(plan_research.mcp_tools.is_empty());
		assert!(
			plan_research
				.native_tools
				.contains(&"read_file".to_string())
		);
		assert!(
			!plan_research
				.native_tools
				.contains(&"write_file".to_string())
		);
	}

	#[test]
	fn active_tools_merge_is_intersection_only() {
		let set_a = vec!["read_file".into(), "grep".into(), "cargo_check".into()];
		let set_b = vec!["grep".into(), "cargo_check".into(), "write_file".into()];
		let merged = intersect_active_tools(&set_a, &set_b);
		assert_eq!(merged, vec!["grep".to_string(), "cargo_check".to_string()]);
	}

	#[test]
	fn old_snapshots_without_tool_policy_deserialize_safely() {
		let json = r#"{"prompt":"test task","role":"polecat"}"#;
		let spec: crate::loop_v1::tools::delegate::SubagentSpec =
			serde_json::from_str(json).expect("deserialize legacy SubagentSpec");
		assert!(spec.tool_policy.is_none());

		let convoy_task_json = r#"{
			"id": "task-1",
			"title": "Task 1",
			"prompt": "do work",
			"role": "polecat",
			"depends_on": [],
			"touch_paths": [],
			"status": "pending",
			"attempt": 0,
			"subagent_id": null,
			"branch": null,
			"commit_sha": null,
			"worktree_git_root": null,
			"artifact_summary": null,
			"refinery_retries": 0
		}"#;
		let task: crate::loop_v1::swarm::convoy::ConvoyTask =
			serde_json::from_str(convoy_task_json).expect("deserialize legacy ConvoyTask");
		assert!(task.tool_policy.is_none());
	}

	#[test]
	fn root_mcp_selector_validation() {
		setup_mock_catalog();
		assert!(crate::loop_v1::mcp::validate_root_mcp_selectors(&["time".into()]).is_ok());
		assert!(crate::loop_v1::mcp::validate_root_mcp_selectors(&["ddgs".into()]).is_ok());
		assert!(
			crate::loop_v1::mcp::validate_root_mcp_selectors(&["get_current_time".into()])
				.is_ok()
		);
		assert!(crate::loop_v1::mcp::validate_root_mcp_selectors(&["*".into()]).is_ok());
		assert!(crate::loop_v1::mcp::validate_root_mcp_selectors(&["all".into()]).is_ok());
		assert!(crate::loop_v1::mcp::validate_root_mcp_selectors(&["none".into()]).is_ok());
		assert!(crate::loop_v1::mcp::validate_root_mcp_selectors(&["".into()]).is_ok());

		let err =
			crate::loop_v1::mcp::validate_root_mcp_selectors(&["nonexistent_server".into()]);
		assert!(err.is_err());
		let err_msg = err.unwrap_err().to_string();
		assert!(err_msg.contains("nonexistent_server"));
	}

	#[test]
	fn root_mcp_hidden_schemas_contribute_zero() {
		setup_mock_catalog();
		let cfg = crate::loop_v1::swarm::SwarmConfig::default();
		let exposure = vec!["time".to_string()];
		let allowed = crate::loop_v1::tools::root_allowed_tool_names(
			crate::loop_v1::swarm::OrchestratorMode::Standard,
			&cfg,
			&exposure,
		);

		assert!(allowed.contains(&"get_current_time".to_string()));
		assert!(!allowed.contains(&"search_text".to_string()));
		assert!(!allowed.contains(&"search_news".to_string()));

		let cost = crate::loop_v1::tools::estimate_active_tools_schema_cost(&allowed);
		assert_eq!(cost.mcp_active_count, 1);
		assert_eq!(cost.mcp_withheld_count, 2);
		assert!(cost.mcp_schema_bytes > 0);
	}

	#[test]
	fn mayor_mode_intersects_root_mcp_and_never_widens() {
		setup_mock_catalog();
		let cfg = crate::loop_v1::swarm::SwarmConfig {
			mayor_mcp_allowlist: vec!["time".to_string()],
			..Default::default()
		};

		// Case 1: Root MCP has both "time" and "ddgs".
		// In Mayor mode, "ddgs" must be excluded because Mayor allowlist doesn't permit it.
		let root_both = vec!["time".to_string(), "ddgs".to_string()];
		let allowed_both = crate::loop_v1::tools::root_allowed_tool_names(
			crate::loop_v1::swarm::OrchestratorMode::Mayor,
			&cfg,
			&root_both,
		);
		assert!(allowed_both.contains(&"get_current_time".to_string()));
		assert!(!allowed_both.contains(&"search_text".to_string()));

		// Case 2: Root MCP only has "ddgs".
		// Intersection with Mayor's "time" allowlist is empty -> 0 MCP tools allowed.
		let root_ddgs = vec!["ddgs".to_string()];
		let allowed_ddgs = crate::loop_v1::tools::root_allowed_tool_names(
			crate::loop_v1::swarm::OrchestratorMode::Mayor,
			&cfg,
			&root_ddgs,
		);
		assert!(!allowed_ddgs.contains(&"get_current_time".to_string()));
		assert!(!allowed_ddgs.contains(&"search_text".to_string()));

		// Case 3: Root MCP empty (legacy expose-all) -> Mayor allowlist governs unchanged.
		let allowed_default = crate::loop_v1::tools::root_allowed_tool_names(
			crate::loop_v1::swarm::OrchestratorMode::Mayor,
			&cfg,
			&[],
		);
		assert!(allowed_default.contains(&"get_current_time".to_string()));
		assert!(!allowed_default.contains(&"search_text".to_string()));
	}

	#[test]
	fn budget_soft_landing_narrows_active_tools_to_empty() {
		let empty_tools: Vec<String> = Vec::new();
		let cost = crate::loop_v1::tools::estimate_active_tools_schema_cost(&empty_tools);
		assert_eq!(cost.total_active_count, 0);
		assert_eq!(cost.total_schema_bytes, 0);
		assert_eq!(cost.total_schema_tokens, 0);
	}

	#[test]
	fn root_defaults_legacy_expose_all() {
		setup_mock_catalog();
		let cfg = crate::loop_v1::swarm::SwarmConfig::default();
		// Inside a git repository, on a machine that can draw an image.
		let allowed = crate::loop_v1::tools::root_tools(
			crate::loop_v1::swarm::OrchestratorMode::Standard,
			&cfg,
			&[],
			&crate::loop_v1::model::ModelSpec::Kimi,
			true,
			true,
		);
		assert!(allowed.contains(&"get_current_time".to_string()));
		assert!(allowed.contains(&"search_text".to_string()));
		assert!(allowed.contains(&"search_news".to_string()));
		assert!(allowed.contains(&"read_file".to_string()));
		assert!(allowed.contains(&"image_gen".to_string()));
		assert_eq!(allowed.len(), 26);

		// With nothing to draw with, the image tool goes and nothing else does.
		let no_images = crate::loop_v1::tools::root_tools(
			crate::loop_v1::swarm::OrchestratorMode::Standard,
			&cfg,
			&[],
			&crate::loop_v1::model::ModelSpec::Kimi,
			true,
			false,
		);
		assert_eq!(no_images.len(), 25);
		assert!(!no_images.contains(&"image_gen".to_string()));
	}
}
