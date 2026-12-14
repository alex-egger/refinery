#![forbid(unsafe_code)]
#![recursion_limit = "256"]

//! Git-Worktree N-Tier Swarm Orchestration Engine (`swarm`).
//!
//! Architecture:
//! - [`OrchestratorMode`](refinery_base::OrchestratorMode): Switches the top-level agent between `Standard` (hybrid) and `Mayor`
//!   (pure architectural meta-orchestrator with strict tool & MCP context discipline).
//! - [`SwarmRole`](refinery_base::SwarmRole): Multi-tier role taxonomy (`RigLead`, `ConvoyLead`, `Polecat`, `Research`)
//!   scaling cleanly to `N` layers of orchestration (`max_depth`).
//! - [`worktree`]: Git worktree isolation (`.loop-worktrees/` on `loop/task-*` branches) supporting
//!   both standalone repos and Cargo monorepos so `N` Polecats never clobber files or `LINE#HASH` anchors.
//! - [`convoy`]: Lightweight DAG waves (`depends_on`, `touch_paths`) & escalations backed by Git branches.
//! - [`contract`]: Persisted task contracts, autonomy envelopes, and bounded evidence receipts.
//! - [`change_spec`]: The change contract `/proofpatch run` and the ProofPatch benches hand a
//!   convoy, and the bounded reader it is read with.
//! - [`persistence`]: Versioned, atomically written JSON snapshots with a per-repository lock and restart recovery.
//! - `refinery`: Bors-style speculative Git batch merge queue & `O(log N)` failure bisector.
//! - [`formulas`]: Parameterized workflow templates (`recon-plan-execute`, `implement-and-verify`, etc.).
//! - [`headless`]: What a short-lived process may ask of the swarm, and what is refused as needing
//!   a live runtime.
//! - `prompts`: Orchestrator/role prompts, Mayor tool policy, and escalation signalling.
//! - `escalate`: Worker `escalate_blocker` tool with turn-stop signalling for the Budget hook.
//! - [`board`]: The convoy board (`post`, `board`) and what reaches a worker between turns.

pub mod board;
pub(crate) mod capability;
pub mod change_spec;
pub mod contract;
pub mod convoy;
pub mod delegate;
pub(crate) mod escalate;
pub mod formulas;
pub mod headless;
pub mod host_patch;
pub mod orchestrate;
pub(crate) mod orchestrate_args;
pub(crate) mod orchestrate_create;
pub mod persistence;
pub(crate) mod refinery;
pub(crate) mod refinery_guards;
pub mod runtime;
pub(crate) mod task_packet;
pub mod tool_exposure;
pub(crate) mod worker_result;
pub mod worktree;

pub(crate) mod prompts;

pub(crate) use contract::EvidenceKind;
#[cfg(test)]
pub(crate) use contract::EvidenceReceipt;
pub use escalate::EscalateBlocker;
pub use prompts::MAYOR_SYSTEM_PROMPT;
pub use prompts::{orchestrator_system_prompt, subagent_role_preamble};
#[cfg(test)]
mod tests;
