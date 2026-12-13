use rig::tool::Tool;

use super::*;

#[test]
fn tasks_role_schema_exposes_canonical_names_and_all_aliases() {
	let params = SwarmOrchestrate.parameters();
	let role = &params["properties"]["tasks"]["items"]["properties"]["role"];
	let listed: Vec<&str> = role["enum"]
		.as_array()
		.expect("role enum")
		.iter()
		.map(|value| value.as_str().expect("string enum value"))
		.collect();
	assert_eq!(listed.len(), ROLE_ALIASES.len(), "schema enum is stale");
	for &(alias, _) in ROLE_ALIASES {
		assert!(listed.contains(&alias), "schema enum missing `{alias}`");
	}

	let description = role["description"].as_str().expect("role description");
	for &canonical in CANONICAL_ROLE_NAMES {
		assert!(
			description.contains(canonical),
			"schema description missing canonical `{canonical}`"
		);
	}
	for &(alias, role) in ROLE_ALIASES {
		if alias != role.as_str() {
			assert!(
				description.contains(alias),
				"schema description missing alias `{alias}`"
			);
		}
	}
	assert!(description.contains("defaults to polecat"));
	assert!(description.contains("rejected"));
}

#[test]
fn scheduler_schema_exposes_status_and_control_operations() {
	let params = SwarmOrchestrate.parameters();
	let actions = params["properties"]["action"]["enum"]
		.as_array()
		.expect("action enum");
	assert!(actions.contains(&json!("scheduler")));
	assert_eq!(
		params["properties"]["scheduler_action"]["enum"],
		json!(["status", "pause", "resume", "start"])
	);
	let description = params["properties"]["scheduler_action"]["description"]
		.as_str()
		.expect("scheduler action description");
	assert!(description.contains("defaults to status"));
	assert!(description.contains("require convoy_id"));
	assert!(SwarmOrchestrate.description().contains("process-local"));
}

#[test]
fn schema_advertises_compact_reads_and_status_action() {
	let params = SwarmOrchestrate.parameters();
	let actions = params["properties"]["action"]["enum"]
		.as_array()
		.expect("action enum");
	assert!(actions.contains(&json!("status")));
	assert_eq!(
		params["properties"]["summary_only"]["type"],
		json!("boolean")
	);
	let description = params["properties"]["summary_only"]["description"]
		.as_str()
		.expect("summary_only description");
	assert!(description.contains("default true"));
}
