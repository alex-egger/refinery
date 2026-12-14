use rig::tool::Tool;

use super::*;

#[test]
fn tasks_role_schema_exposes_the_canonical_names_without_the_aliases() {
	let params = SwarmOrchestrate.parameters();
	let role = &params["properties"]["tasks"]["items"]["properties"]["role"];
	assert_eq!(role["enum"], json!(CANONICAL_ROLE_NAMES));

	let description = role["description"].as_str().expect("role description");
	assert!(description.contains("defaults to polecat"));
	assert!(description.contains("rejected"));
	for &canonical in CANONICAL_ROLE_NAMES {
		if canonical == "polecat" {
			// The default is named because it is the one fact the enum does not carry.
			continue;
		}
		assert!(
			!description.contains(canonical),
			"description restates canonical `{canonical}`; the enum already names it"
		);
	}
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
