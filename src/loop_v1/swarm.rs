//! Git-Worktree N-Tier Swarm Orchestration Engine (`swarm`).
//!
//! Architecture:
//! - [`OrchestratorMode`]: Switches the top-level agent between `Standard` (hybrid) and `Mayor`
//!   (pure architectural meta-orchestrator with strict tool & MCP context discipline).
//! - [`SwarmRole`]: Multi-tier role taxonomy (`RigLead`, `ConvoyLead`, `Polecat`, `Research`)
//!   scaling cleanly to `N` layers of orchestration (`max_depth`).
//! - [`worktree`]: Git worktree isolation (`.loop-worktrees/` on `loop/task-*` branches) supporting
//!   both standalone repos and Cargo monorepos so `N` Polecats never clobber files or `LINE#HASH` anchors.
//! - [`convoy`]: Lightweight DAG waves (`depends_on`, `touch_paths`) & escalations backed by Git branches.
//! - [`contract`]: Persisted task contracts, autonomy envelopes, and bounded evidence receipts.
//! - [`persistence`]: Versioned, atomically written JSON snapshots with a per-repository lock and restart recovery.
//! - [`refinery`]: Bors-style speculative Git batch merge queue & `O(log N)` failure bisector.
//! - [`formulas`]: Parameterized workflow templates (`recon-plan-execute`, `implement-and-verify`, etc.).
//! - [`witness`]: Deterministic Rust loop/stall watchdog for cheap worker models.
//! - [`types`]: Mode/role taxonomy, live [`SwarmConfig`], and depth-limit constants.
//! - [`config`]: Global swarm config snapshot/update accessors.
//! - [`prompts`]: Orchestrator/role prompts, Mayor tool policy, and escalation signalling.
//! - [`escalate`]: Worker `escalate_blocker` tool with turn-stop signalling for the Budget hook.

pub(crate) mod contract;
pub(crate) mod convoy;
pub(crate) mod delegate;
pub(crate) mod escalate;
pub(crate) mod formulas;
pub(crate) mod host_patch;
pub(crate) mod orchestrate;
pub(crate) mod orchestrate_args;
pub(crate) mod orchestrate_create;
pub(crate) mod persistence;
pub(crate) mod refinery;
pub(crate) mod refinery_guards;
pub(crate) mod runtime;
pub(crate) mod task_packet;
pub(crate) mod tool_exposure;
pub(crate) mod witness;
pub(crate) mod worker_result;
pub(crate) mod worktree;

pub(crate) mod config;
pub(crate) mod prompts;
pub(crate) use refinery_base::role_launch;
pub(crate) use refinery_base::specialists;
pub(crate) mod types;

pub(crate) use config::{swarm_config_snapshot, update_swarm_config};
pub(crate) use contract::EvidenceKind;
#[cfg(test)]
pub(crate) use contract::EvidenceReceipt;
pub(crate) use escalate::EscalateBlocker;
#[cfg(test)]
pub(crate) use prompts::MAYOR_SYSTEM_PROMPT;
pub(crate) use prompts::{
	ESCALATION_SIGNAL_PREFIX, FINAL_MARKER, mayor_allowed_tool_names,
	orchestrator_system_prompt, specialist_role_for_skill, subagent_role_preamble,
};
#[cfg(test)]
pub(crate) use types::MAX_SWARM_DEPTH_CEILING;
pub(crate) use types::{OrchestratorMode, SwarmConfig, SwarmRole};
#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_tables_agree_and_no_name_is_listed_twice() {
		for role in SwarmRole::EVERY {
			let canonical = role.as_str();
			assert_eq!(SwarmRole::parse(canonical), *role, "{canonical}");
			assert!(
				crate::loop_v1::swarm::role_launch::CANONICAL_ROLE_NAMES.contains(&canonical),
				"{canonical} is missing from the canonical names"
			);
			assert_eq!(
				role.is_specialist(),
				!matches!(
					role,
					SwarmRole::Research
						| SwarmRole::Polecat
						| SwarmRole::ConvoyLead
						| SwarmRole::RigLead
				),
				"{canonical}"
			);
		}
		let names: Vec<&str> = SwarmRole::ALIASES.iter().map(|(name, _)| *name).collect();
		let mut sorted = names.clone();
		sorted.sort_unstable();
		sorted.dedup();
		assert_eq!(names.len(), sorted.len(), "{names:?}");
		for (name, role) in SwarmRole::ALIASES {
			assert!(SwarmRole::EVERY.contains(role), "alias {name}");
		}
	}
}
