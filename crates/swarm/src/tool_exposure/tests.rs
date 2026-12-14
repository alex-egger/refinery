use super::*;
use refinery_mcp::publish_shared_mcp_catalog;
use refinery_toolpack::{root_set::root_allowed_tool_names, root_tools, switches};
use rig::tool::DynamicTool;
use std::collections::BTreeMap;
use std::sync::Mutex;

// The switches a lab run installs are process state: the plan and list tests here run beside
// the switch test below in this same binary, and every one of them takes this lock, so no
// list is ever built under the other's switches.
static SERIES: Mutex<()> = Mutex::new(());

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
	let _serial = SERIES.lock().unwrap();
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
	let _serial = SERIES.lock().unwrap();
	let policy = TaskToolPolicy {
		native_tools: Some(vec!["delegate_task".into(), "cargo_verify".into()]),
		mcp_tools: None,
	};
	let plan = compile_exposure_plan("polecat", 1, 4, false, Some(&policy), &[]);
	assert_eq!(plan.native_tools, vec!["cargo_verify".to_string()]);
}

#[test]
fn mcp_cannot_widen_configured_worker_ceiling() {
	let _serial = SERIES.lock().unwrap();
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
	let effective = narrow_child_policy(Some(&parent_no_mcp), Some(child_wants_mcp.clone()));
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
	let effective = narrow_child_policy(Some(&parent_with_time), Some(child_mixed)).unwrap();
	assert_eq!(effective.mcp_tools, Some(vec!["time".to_string()]));
}

#[test]
fn absent_policy_preserves_legacy_behavior() {
	let _serial = SERIES.lock().unwrap();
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
fn old_snapshots_without_tool_policy_deserialize_safely() {
	let json = r#"{"prompt":"test task","role":"polecat"}"#;
	let spec: crate::delegate::SubagentSpec =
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
	let task: crate::convoy::ConvoyTask =
		serde_json::from_str(convoy_task_json).expect("deserialize legacy ConvoyTask");
	assert!(task.tool_policy.is_none());
}

#[test]
fn root_mcp_selector_validation() {
	setup_mock_catalog();
	assert!(refinery_mcp::validate_root_mcp_selectors(&["time".into()]).is_ok());
	assert!(refinery_mcp::validate_root_mcp_selectors(&["ddgs".into()]).is_ok());
	assert!(refinery_mcp::validate_root_mcp_selectors(&["get_current_time".into()]).is_ok());
	assert!(refinery_mcp::validate_root_mcp_selectors(&["*".into()]).is_ok());
	assert!(refinery_mcp::validate_root_mcp_selectors(&["all".into()]).is_ok());
	assert!(refinery_mcp::validate_root_mcp_selectors(&["none".into()]).is_ok());
	assert!(refinery_mcp::validate_root_mcp_selectors(&["".into()]).is_ok());

	let err = refinery_mcp::validate_root_mcp_selectors(&["nonexistent_server".into()]);
	assert!(err.is_err());
	let err_msg = err.unwrap_err().to_string();
	assert!(err_msg.contains("nonexistent_server"));
}

#[test]
fn mayor_mode_intersects_root_mcp_and_never_widens() {
	let _serial = SERIES.lock().unwrap();
	setup_mock_catalog();
	let cfg = refinery_base::SwarmConfig {
		mayor_mcp_allowlist: vec!["time".to_string()],
		..Default::default()
	};

	// Case 1: Root MCP has both "time" and "ddgs".
	// In Mayor mode, "ddgs" must be excluded because Mayor allowlist doesn't permit it.
	let root_both = vec!["time".to_string(), "ddgs".to_string()];
	let allowed_both =
		root_allowed_tool_names(refinery_base::OrchestratorMode::Mayor, &cfg, &root_both);
	assert!(allowed_both.contains(&"get_current_time".to_string()));
	assert!(!allowed_both.contains(&"search_text".to_string()));

	// Case 2: Root MCP only has "ddgs".
	// Intersection with Mayor's "time" allowlist is empty -> 0 MCP tools allowed.
	let root_ddgs = vec!["ddgs".to_string()];
	let allowed_ddgs =
		root_allowed_tool_names(refinery_base::OrchestratorMode::Mayor, &cfg, &root_ddgs);
	assert!(!allowed_ddgs.contains(&"get_current_time".to_string()));
	assert!(!allowed_ddgs.contains(&"search_text".to_string()));

	// Case 3: Root MCP empty (legacy expose-all) -> Mayor allowlist governs unchanged.
	let allowed_default =
		root_allowed_tool_names(refinery_base::OrchestratorMode::Mayor, &cfg, &[]);
	assert!(allowed_default.contains(&"get_current_time".to_string()));
	assert!(!allowed_default.contains(&"search_text".to_string()));
}

#[test]
fn root_defaults_legacy_expose_all() {
	let _serial = SERIES.lock().unwrap();
	setup_mock_catalog();
	let cfg = refinery_base::SwarmConfig::default();
	// Inside a git repository, on a machine that can draw an image.
	let allowed = root_tools(
		refinery_base::OrchestratorMode::Standard,
		&cfg,
		&[],
		&refinery_base::ModelSpec::Kimi,
		true,
		true,
	);
	assert!(allowed.contains(&"get_current_time".to_string()));
	assert!(allowed.contains(&"search_text".to_string()));
	assert!(allowed.contains(&"search_news".to_string()));
	assert!(allowed.contains(&"read_file".to_string()));
	assert!(allowed.contains(&"image_gen".to_string()));
	assert!(allowed.contains(&"image_read".to_string()));
	assert!(allowed.contains(&"scratchpad".to_string()));
	assert!(allowed.contains(&"ooda".to_string()));
	assert_eq!(allowed.len(), 41);

	// With nothing to draw with, the image tool goes and nothing else does: reading a
	// picture needs no engine.
	let no_images = root_tools(
		refinery_base::OrchestratorMode::Standard,
		&cfg,
		&[],
		&refinery_base::ModelSpec::Kimi,
		true,
		false,
	);
	assert_eq!(no_images.len(), 40);
	assert!(!no_images.contains(&"image_gen".to_string()));
	assert!(no_images.contains(&"image_read".to_string()));
}

#[test]
fn a_worker_list_leaves_out_what_the_run_switched_out() {
	let _serial = SERIES.lock().unwrap();
	switches::set(Some(
		switches::ToolSwitches::new(
			Some(&["grep".to_string(), "web_fetch".to_string()]),
			None,
		)
		.expect("valid switches"),
	));

	// A hosted worker's plan, for a hosted model and for the model on this machine alike.
	for model in [
		refinery_base::ModelSpec::Glm,
		refinery_base::ModelSpec::Local,
	] {
		let plan = compile_exposure_plan_for_model("polecat", 1, 4, false, None, &[], &model);
		assert!(
			!plan.native_tools.contains(&"grep".to_string()),
			"{model:?} was still offered grep"
		);
		assert!(
			!plan.native_tools.contains(&"web_fetch".to_string()),
			"{model:?} was still offered web_fetch"
		);
		assert!(
			plan.native_tools.contains(&"read_file".to_string()),
			"{model:?} lost a tool no switch named"
		);
	}
	switches::set(None);

	// With nothing installed, the polecat pack is what it was before.
	let plan = compile_exposure_plan_for_model(
		"polecat",
		1,
		4,
		false,
		None,
		&[],
		&refinery_base::ModelSpec::Glm,
	);
	assert!(plan.native_tools.contains(&"grep".to_string()));
}
