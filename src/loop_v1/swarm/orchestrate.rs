//! Unified orchestrator-facing control tool for Git-native Convoys and worktrees.

mod args;
mod dispatch;
mod render;
mod schema;

pub use self::args::SwarmOrchestrateArgs;
pub(crate) use self::dispatch::execute_swarm_action_json;
pub(super) use self::render::render_convoy;
pub use self::schema::SwarmOrchestrate;

#[cfg(test)]
use rig::tool::Tool;

#[cfg(test)]
use self::dispatch::guard_mayor_only_actions;
#[cfg(test)]
use crate::loop_v1::swarm::convoy::ConvoyTaskSpec;
#[cfg(test)]
use serde_json::json;

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::swarm::SwarmRole;

	#[test]
	fn orchestrate_schema_exposes_git_native_controls() {
		let schema = SwarmOrchestrate.parameters();
		let actions = schema["properties"]["action"]["enum"]
			.as_array()
			.expect("action enum");
		assert!(actions.contains(&json!("dispatch")));
		assert!(actions.contains(&json!("refinery")));
		assert!(!SwarmOrchestrate.description().contains("Beads issue"));
	}

	#[test]
	fn parses_research_as_read_only_role() {
		assert_eq!(SwarmRole::parse("research"), SwarmRole::Research);
		assert!(!SwarmRole::Research.mutates_workspace());
	}

	#[tokio::test]
	async fn child_context_refuses_prune_but_allows_read_only_actions() {
		use crate::loop_v1::{
			swarm::convoy::create_convoy,
			tools::workspace::{SwarmTaskContext, with_task_workspace},
		};

		let convoy = create_convoy(
			"Guard test",
			"Verify child authorization",
			vec![ConvoyTaskSpec {
				id: "t".to_string(),
				title: "Task".to_string(),
				prompt: "do it".to_string(),
				role: None,
				depends_on: Vec::new(),
				touch_paths: Vec::new(),
				acceptance_filter: None,
				model: None,
				max_turns: None,
				contract: None,
				autonomy: None,
				tool_policy: None,
			}],
		)
		.expect("convoy fixture");

		with_task_workspace(SwarmTaskContext::new_root(1, 4), async {
			let denial = guard_mayor_only_actions("prune", false).unwrap_err();
			assert!(denial.contains("Mayor-only"), "{denial}");
			let denial = guard_mayor_only_actions("prune", true).unwrap_err();
			assert!(denial.contains("Mayor-only"), "{denial}");
			let denial = guard_mayor_only_actions("worktrees", true).unwrap_err();
			assert!(denial.contains("Mayor-only"), "{denial}");
			let denial = guard_mayor_only_actions("config", false).unwrap_err();
			assert!(denial.contains("Mayor-only"), "{denial}");

			assert!(guard_mayor_only_actions("list", false).is_ok());
			assert!(guard_mayor_only_actions("show", false).is_ok());
			assert!(guard_mayor_only_actions("worktrees", false).is_ok());

			let list = execute_swarm_action_json(json!({"action": "list"}))
				.await
				.expect("child list must remain available");
			assert!(list.contains(convoy.id.as_str()), "{list}");
			let show =
				execute_swarm_action_json(json!({"action": "show", "convoy_id": convoy.id}))
					.await
					.expect("child show must remain available");
			assert!(show.contains("Guard test"), "{show}");
		})
		.await;
	}

	#[test]
	fn mayor_context_retains_prune_and_config_capability() {
		assert!(crate::loop_v1::tools::workspace::current_task_context().is_none());
		assert!(guard_mayor_only_actions("prune", true).is_ok());
		assert!(guard_mayor_only_actions("config", true).is_ok());
	}
}
