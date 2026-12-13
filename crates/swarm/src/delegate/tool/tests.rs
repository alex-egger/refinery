use super::*;
use serde_json::json;

#[test]
fn lifecycle_defaults_match_the_public_result_contract() {
	for action in ["status", "list"] {
		let args: DelegateTaskArgs =
			serde_json::from_value(json!({ "action": action })).expect("args");
		assert_eq!(
			with_lifecycle_read_defaults(args).summary_only,
			Some(true),
			"action={action}"
		);
	}
	let result: DelegateTaskArgs =
		serde_json::from_value(json!({ "action": "result" })).expect("args");
	assert_eq!(with_lifecycle_read_defaults(result).summary_only, None);
	for requested in [false, true] {
		let explicit: DelegateTaskArgs = serde_json::from_value(json!({
			"action": "result",
			"summary_only": requested
		}))
		.expect("args");
		assert_eq!(
			with_lifecycle_read_defaults(explicit).summary_only,
			Some(requested)
		);
	}
	let spawn: DelegateTaskArgs =
		serde_json::from_value(json!({ "task": "work" })).expect("args");
	assert_eq!(with_lifecycle_read_defaults(spawn).summary_only, None);
}

/// `parameters()` encoded byte length before the nested `tasks.items` prose was tersed.
/// What the specialist names cost in the two role enums: the eleven of the first batch, the
/// four asked for on 2026-12-06 after them, the two asked for on 2026-12-05 after
/// those, and `blue_team`, asked for on 2026-12-06. The ceiling was re-based by those and
/// by nothing else.
const PRECOMPRESSION_PARAMETERS_BYTES: usize = 4119;
const NAMES_BYTES: usize = 522;

#[test]
fn batch_item_schema_is_terse_but_keeps_every_field_and_top_level_guidance() {
	let params = <DelegateTask as rig::tool::Tool>::parameters(&DelegateTask);
	let encoded = serde_json::to_string(&params).expect("serializable schema");
	let ceiling = PRECOMPRESSION_PARAMETERS_BYTES + NAMES_BYTES;
	assert!(
		encoded.len() < ceiling,
		"schema grew: {} >= {ceiling}",
		encoded.len()
	);
	assert!(
		!encoded.contains("$ref"),
		"provider compatibility requires inline schemas"
	);

	let tasks = &params["properties"]["tasks"];
	assert_eq!(
		tasks["description"],
		json!("Batch of concurrent subtasks to execute")
	);
	let item = &tasks["items"];
	assert_eq!(item["type"], "object");
	assert_eq!(item["required"], json!(["prompt"]));
	let mut roles: Vec<&str> = vec!["research", "polecat", "engineer"];
	roles.extend_from_slice(&refinery_base::role_launch::CANONICAL_ROLE_NAMES[2..]);
	assert_eq!(item["properties"]["role"]["enum"], json!(roles));
	for field in [
		"prompt",
		"role",
		"model",
		"max_turns",
		"max_tokens",
		"max_cost_usd",
		"required_tools",
		"worktree",
		"owns",
		"reads",
		"tool_policy",
		"skills",
	] {
		assert!(item["properties"].get(field).is_some(), "missing `{field}`");
		if field != "role" {
			assert!(
				item["properties"][field]["description"]
					.as_str()
					.is_some_and(|description| !description.is_empty()),
				"`{field}` lost its description"
			);
		}
	}
	assert_eq!(
		params["properties"]["owns"]["description"],
		json!(
			"Crate-relative paths this worker owns for write access (exact or descendant; empty = unrestricted)"
		)
	);
	assert!(
		params["properties"]["skills"]["type"] == json!("array"),
		"a single task names skills too"
	);
	assert_eq!(
		params["properties"]["action"]["enum"],
		json!([
			"run", "delegate", "cancel", "status", "list", "steer", "result", "land"
		])
	);
	println!(
		"delegate_task parameters JSON: ceiling {} -> {} bytes ({} to spare)",
		PRECOMPRESSION_PARAMETERS_BYTES + NAMES_BYTES,
		encoded.len(),
		ceiling - encoded.len()
	);
}
