//! Loop Lab schema, execution, evidence, and comparison.

mod agent;
mod cli;
mod compare;
mod fixture;
mod model;
mod process;
mod runner;

// The loop_lab module stays private, but its two process entry points must be reachable from
// the binary crate. Public inherent facades on the already-public AgentLoop avoid widening the
// module surface or duplicating CLI logic in main.rs.
impl crate::loop_v1::AgentLoop {
	pub fn run_lab_cli(args: &[String]) -> i32 {
		cli::run_lab_cli(args)
	}

	pub fn run_lab_agent_cli() -> i32 {
		cli::run_lab_agent_cli()
	}
}

pub(crate) use compare::compare_reports;
pub(crate) use model::{candidate_fingerprint, suite_fingerprint};
