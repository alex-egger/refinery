//! Orchestrator/subagent prompt contracts, Mayor tool policy, and escalation signalling.

use crate::loop_v1::{
	mcp::select_mcp_tool_names,
	swarm::types::{SwarmConfig, SwarmRole},
};

/// Dedicated system prompt instructing the Mayor (Depth 0) on Gas Town N-tier swarm orchestration.
pub(crate) static MAYOR_SYSTEM_PROMPT: &str = include_str!("../../mayor_system.md");

/// Sentinel prefix emitted by `escalate_blocker` so `BudgetEnforcementHook` immediately
/// terminates the worker's turn cleanly without burning extra completion tokens.
pub(crate) const ESCALATION_SIGNAL_PREFIX: &str = "[[SWARM_ESCALATION_TRIGGERED]]:";

/// Compose the stable orchestrator preamble. The Mayor contract is conditional so `config mode`
/// can switch policy dynamically without rebuilding the provider agent.
pub(crate) fn orchestrator_system_prompt(base: &str, startup: &SwarmConfig) -> String {
	format!(
		"{base}\n\n---\n# Conditional Mayor / Meta-Orchestrator Contract\n\
		 Runtime mode is available through `swarm_orchestrate(action: 'config')`. Startup mode: `{}`.\n\
		 When mode is `mayor`, every rule below is mandatory and direct mutation tools are also blocked by the runtime.\n\
		 When mode is `standard`, the base operating contract above governs and these Mayor-specific restrictions are optional.\n\
		 You may switch modes with `swarm_orchestrate(action: 'config', mode: 'standard'|'mayor')`.\n\n{}",
		startup.mode.as_str(),
		MAYOR_SYSTEM_PROMPT
	)
}

/// Exact tool allowlist enforced on every completion turn when `OrchestratorMode::Mayor` is active.
///
/// Direct file mutation (`write_file`, `patch_lines`, `append_file`, `delete_file`, `move_file`,
/// `create_directory`, `refactor_rename`) and heavy local Cargo builds (`cargo_test`, `cargo_verify`,
/// `cargo_fmt`) are withheld so the Mayor leads purely via orientation + Swarm Convoys/Delegation.
pub(crate) fn mayor_allowed_tool_names(cfg: &SwarmConfig) -> Vec<String> {
	let mut allowed: Vec<String> = vec![
		"read_directory",
		"read_file",
		"file_outline",
		"web_fetch",
		"docs_search",
		"pdf_read",
		"grep",
		"find_symbol",
		"ast_query",
		"inspect_crate",
		"workspace_diff",
		"checkpoint_workspace",
		"delegate_task",
		"swarm_orchestrate",
	]
	.into_iter()
	.map(str::to_string)
	.collect();

	for mcp_tool in select_mcp_tool_names(&cfg.mayor_mcp_allowlist) {
		if !allowed.contains(&mcp_tool) {
			allowed.push(mcp_tool);
		}
	}
	allowed
}

/// Build the role-specific system prompt for a child subagent at `(depth, max_depth)`.
pub(crate) fn subagent_role_preamble(
	role: SwarmRole,
	depth: usize,
	max_depth: usize,
	isolated_worktree: bool,
) -> String {
	match role {
		SwarmRole::RigLead => format!(
			"You are a **Rig Lead** (canonical `rig_lead`; aliases `rig-lead`, `epic_lead`, `architect`), an epic sub-orchestrator at Depth {depth}/{max_depth}.\n\
			 - You are assigned a Rig scope, not a worktree: you cannot edit source files. Map boundaries with read-only tools.\n\
			 - While depth < max_depth, spawn atomic work with `delegate_task` (`task`/`tasks`, `background`) or `swarm_orchestrate(action: 'create' | 'formula')`; track workers with `delegate_task(action: 'list' | 'status' | 'result')`.\n\
			 - Inspect Convoys and blockers with `swarm_orchestrate(action: 'list' | 'show' | 'escalations' | 'health')`; prefer `auto_refinery` over manual landing.\n\
			 - Give Polecats disjoint `touch_paths` and concrete contracts. Wait for children, synthesize their results, and call `escalate_blocker(summary, details)` for out-of-scope conflicts."
		),
		SwarmRole::ConvoyLead => format!(
			"You are a **Convoy Lead** (canonical `convoy_lead`; aliases `convoy-lead`, `lead`, `planner`), a wave sub-orchestrator at Depth {depth}/{max_depth}.\n\
			 - You are assigned a feature wave, not a worktree: inspect exact types, line ranges, and call sites with read-only tools; never edit source files.\n\
			 - Decompose into atomic `polecat` and `research` tasks via `delegate_task` (`task`/`tasks`) or `swarm_orchestrate(action: 'create' | 'formula')`. You may use `action: 'dispatch' | 'refinery'`, but prefer `auto_refinery`.\n\
			 - Track workers with `delegate_task(action: 'list' | 'status' | 'result')`; inspect DAG state and blockers with `swarm_orchestrate(action: 'list' | 'show' | 'escalations' | 'health')`.\n\
			 - Require disjoint `touch_paths` and explicit acceptance contracts per task; call `escalate_blocker(summary, details)` when requirements conflict. Wait for descendants before concluding."
		),
		SwarmRole::Polecat => {
			let wt_note = if isolated_worktree {
				"You are editing an isolated worktree (`.loop-worktrees/task-<id>` on `loop/task-<id>`)."
			} else {
				"You are working in the shared workspace (worktree isolation is disabled)."
			};
			format!(
				"You are a **Polecat** (canonical `polecat`; aliases `engineer`, `worker`, `impl`), the mutation-capable engineer worker at Depth {depth}/{max_depth}.\n\
				 {wt_note}\n\
				 - You are assigned one task: keep edits strictly inside its `touch_paths`. Do not delegate.\n\
				 - Run `cargo_verify` before finishing; if the task prompt names an `acceptance_filter`, also run the scoped `cargo_test(filter: ...)` it specifies.\n\
				 - The harness automatically commits your branch and completes/queues the task for Refinery; no status or completion action exists. Cancelled/failed branches and worktrees are preserved.\n\
				 - For a blocking contradiction, call `escalate_blocker(summary, details, options?)` immediately: it registers the blocker and ends your turn.\n\
				 - Finish with a concise summary of modified files, key symbols, and verification status."
			)
		}
		SwarmRole::Research => format!(
			"You are a **Scout** (canonical `research`, read-only) at Depth {depth}/{max_depth}.\n\
			 - You have no write/Cargo-mutation or orchestration tools; use surgical reads and `cargo_check` only.\n\
			 - Locate symbols, signatures, file outlines, and exact lines. Return a dense report citing paths, `LINE#HASH` spans, and type contracts.\n\
			 - If reconnaissance cannot proceed, call `escalate_blocker(summary, details)` instead of guessing."
		),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn all_contracts() -> Vec<String> {
		let mut prompts = vec![orchestrator_system_prompt("base", &SwarmConfig::default())];
		for role in [
			SwarmRole::RigLead,
			SwarmRole::ConvoyLead,
			SwarmRole::Polecat,
			SwarmRole::Research,
		] {
			prompts.push(subagent_role_preamble(role, 1, 4, true));
		}
		prompts
	}

	#[test]
	fn mayor_allowlist_excludes_direct_write_and_heavy_cargo_tools() {
		let cfg = SwarmConfig::default();
		let tools = mayor_allowed_tool_names(&cfg);
		assert!(tools.contains(&"swarm_orchestrate".to_string()));
		assert!(tools.contains(&"delegate_task".to_string()));
		assert!(tools.contains(&"read_file".to_string()));
		for forbidden in [
			"write_file",
			"patch_lines",
			"delete_file",
			"cargo_test",
			"cargo_verify",
		] {
			assert!(
				!tools.contains(&forbidden.to_string()),
				"{forbidden} must be withheld"
			);
		}
	}

	#[test]
	fn prompts_never_advertise_nonexistent_actions() {
		for prompt in all_contracts() {
			let lowered = prompt.to_ascii_lowercase();
			for stale in [
				"create_convoy",
				"claim_wave",
				"report_done",
				"report_blocked",
				"molty",
				"apply_formula",
				"run_refinery",
			] {
				assert!(
					!lowered.contains(stale),
					"stale action `{stale}` leaked into prompt: {prompt}"
				);
			}
		}
	}

	#[test]
	fn lead_prompts_use_registered_delegation_and_orchestration_actions() {
		for role in [SwarmRole::RigLead, SwarmRole::ConvoyLead] {
			let prompt = subagent_role_preamble(role, 1, 4, false);
			for api in [
				"delegate_task(action: 'list' | 'status' | 'result')",
				"swarm_orchestrate(action: 'list' | 'show' | 'escalations' | 'health')",
				"escalate_blocker",
			] {
				assert!(prompt.contains(api), "{role:?} prompt missing `{api}`");
			}
			assert!(
				!prompt.contains("write_file"),
				"{role:?} must not edit source"
			);
		}
		let convoy_lead = subagent_role_preamble(SwarmRole::ConvoyLead, 1, 4, false);
		assert!(convoy_lead.contains("action: 'create' | 'formula'"));
		assert!(convoy_lead.contains("action: 'dispatch' | 'refinery'"));
		assert!(convoy_lead.contains("auto_refinery"));
	}

	#[test]
	fn polecat_prompt_states_harness_owned_commit_and_lifecycle() {
		let prompt = subagent_role_preamble(SwarmRole::Polecat, 2, 4, true);
		for required in [
			"isolated worktree",
			"touch_paths",
			"cargo_verify",
			"automatically commits",
			"escalate_blocker",
		] {
			assert!(
				prompt.contains(required),
				"Polecat prompt missing `{required}`"
			);
		}
		assert!(!prompt.contains("delegate_task"));
		assert!(!prompt.contains("swarm_orchestrate"));
	}

	#[test]
	fn compressed_mayor_contract_keeps_mandatory_semantics_and_byte_budget() {
		const PRECOMPRESSION_BYTES: usize = 4774;
		let contract = MAYOR_SYSTEM_PROMPT;
		let ratio = contract.len() * 100 / PRECOMPRESSION_BYTES;
		assert!(
			(45..=60).contains(&ratio),
			"Mayor contract is {ratio}% of its original size ({} bytes)",
			contract.len()
		);
		let lowered = contract.to_ascii_lowercase();
		for required in [
			"meta-orchestrator",
			"depth 0",
			"cargo tools",
			"line#hash",
			"engineer",
			"worker",
			"impl",
			"convoy-lead",
			"epic_lead",
			"architect",
			"max_depth",
			"no write",
			"escalate_blocker",
			"delegate_task",
			"swarm_orchestrate",
			"scheduler_action",
			"auto_refinery",
			"convoys.json",
			"memory-only",
			"mutations/json",
			"running",
			"generation fences",
			"auto-dispatch",
			"loop/task-<id>",
			"out-of-scope",
			"cargo_verify",
			".loop-worktrees/_refinery",
			"dirty host",
			"stash/reset/rewrite",
			"loop/refinery",
			"acceptance_filter",
			"cargo_test(filter)",
			"depends_on",
			"touch_paths",
			"workspace_diff",
			"resolve_escalation",
			"scout",
			"disjoint",
			"monitor",
		] {
			assert!(
				lowered.contains(&required.to_ascii_lowercase()),
				"missing `{required}`"
			);
		}
		assert!(lowered.contains("`config`/`prune` mayor-only"));
		println!(
			"Mayor contract: {PRECOMPRESSION_BYTES} -> {} bytes (saved {} bytes, {ratio}%)",
			contract.len(),
			PRECOMPRESSION_BYTES - contract.len()
		);
	}
}
