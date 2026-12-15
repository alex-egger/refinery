use super::super::Workbench;
use super::*;

#[test]
fn ops_drawer_uses_real_counts_and_labels() {
	let wb = Workbench::new();
	let queued = Vec::new();
	let status = StatusSnapshot {
		workspace: "shared-repo",
		model: "glm",
		tool_count: 9,
		message_count: 7,
		verbosity: super::super::super::state::Verbosity::Compact,
		session_cost: 0.123,
		max_session_cost_usd: None,
		session_unpriced: 0,
		session_tokens: 512,
		session_cached_tokens: 0,
		queued_prompts: 4,
		queued_items: &queued,
		active_subagents: 2,
		queued_subagents: 5,
		completed_subagents: 8,
		unverified_files: 0,
		turn: None,
	};
	let text = build_ops_drawer(&wb, &status, 100)
		.into_iter()
		.map(|l| l.to_string())
		.collect::<String>();
	assert!(text.contains("shared checkout: shared-repo"));
	assert!(text.contains("global budget"));
	assert!(text.contains("0.12300"));
	assert!(text.contains("global swarm"));
	assert!(text.contains("convoys: shared durable state"));
	assert!(text.contains("2 active"));
	assert!(text.contains("5 queued"));
	assert!(text.contains("8 done"));
}
