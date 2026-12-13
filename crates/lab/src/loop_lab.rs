//! Loop Lab schema, execution, evidence, and comparison.

mod agent;
mod cli;
mod compare;
mod fixture;
mod ledger;
mod model;
mod process;
mod runner;

// The two process entry points, `refinery lab` and `refinery lab-agent`: free functions, as the
// agent loop is another crate's type and takes no methods from here.
pub fn run_lab_cli(args: &[String]) -> i32 {
	cli::run_lab_cli(args)
}

pub fn run_lab_agent_cli() -> i32 {
	cli::run_lab_agent_cli()
}

pub(crate) use model::{candidate_fingerprint, suite_fingerprint};
