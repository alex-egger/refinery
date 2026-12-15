#![forbid(unsafe_code)]

//! Multi-dimensional execution budgets (turns, tokens, and USD spend) and graceful
//! soft-landing synthesis hooks for orchestrator and subagent runs.
//!
//! The limits themselves and the ledger that keeps the spend are the base's
//! (`refinery_base::config` and `refinery_base::accounting`); this crate is what enforces
//! them while a run goes on:
//! - `limits`: per-run limits, step telemetry, and limit argument parsing.
//! - `hook`: `rig` lifecycle hook enforcing the resolved budgets.
//! - `notify`: budget warnings, synthesis notices, and escalation signaling.

use refinery_base::accounting;
use refinery_base::config;
mod hook;
mod limits;
mod notify;
#[cfg(test)]
mod tests;

pub use config::SharedBudget;
pub use config::{
	BudgetConfig, DEFAULT_SUBAGENT_MAX_TURNS, ENGINE_HARD_MAX_TURNS, GLOBAL_BUDGET,
	MAX_ORCHESTRATOR_TURNS_CEILING, MAX_SUBAGENT_TURNS_CEILING, active_budget,
};
pub use hook::{BudgetEnforcementHook, RetryCarry};
pub use limits::{
	BudgetStepEvent, SubagentRunLimits, parse_token_budget, parse_turn_limit, parse_usd_budget,
};
pub use notify::{ESCALATION_SIGNAL_PREFIX, FINAL_MARKER, final_report_of};
