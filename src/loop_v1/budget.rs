//! Multi-dimensional execution budgets (turns, tokens, and USD spend) and graceful
//! soft-landing synthesis hooks for orchestrator and subagent runs.
//!
//! This module is the stable facade for budget implementation details split across:
//! - [`config`]: user-configurable limits and the shared live budget state.
//! - [`accounting`]: cumulative spend/token ledger and per-step usage reduction.
//! - [`limits`]: per-run limits, step telemetry, and limit argument parsing.
//! - [`hook`]: `rig` lifecycle hook enforcing the resolved budgets.
//! - [`notify`]: budget warnings, synthesis notices, and escalation signaling.

mod accounting;
mod config;
mod hook;
mod limits;
mod notify;
#[cfg(test)]
mod tests;

#[allow(unused_imports)] // Stable facade path; not referenced directly inside the crate.
pub use config::SharedBudget;
pub use config::{
	BudgetConfig, DEFAULT_ORCHESTRATOR_MAX_TURNS, DEFAULT_SUBAGENT_MAX_TURNS,
	ENGINE_HARD_MAX_TURNS, GLOBAL_BUDGET, MAX_ORCHESTRATOR_TURNS_CEILING,
	MAX_SUBAGENT_TURNS_CEILING, active_budget, with_session_budget, with_session_budget_sync,
};
pub use hook::BudgetEnforcementHook;
pub use limits::{
	BudgetStepEvent, SubagentRunLimits, parse_token_budget, parse_turn_limit, parse_usd_budget,
};
