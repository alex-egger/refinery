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

// Kept as one stable facade: in-crate tests and sibling modules import the canonical names here
// rather than reaching into private implementation modules.
#[allow(unused_imports)]
pub(crate) use cli::{run_lab_agent_cli, run_lab_cli};
#[allow(unused_imports)]
pub(crate) use compare::{
	LabCaseComparison, LabComparison, compare_reports, parse_comparison_json,
};
#[allow(unused_imports)]
pub(crate) use model::{
	AcceptanceRecord, AgentTelemetry, CandidateConfig, FixtureEvidence, LabCase, LabRunReport,
	LabSuite, RunSummary, TrialRecord, candidate_fingerprint, honest_cost_per_verified,
	parse_candidate_config_json, parse_candidate_config_toml, parse_lab_run_report_json,
	parse_lab_run_report_toml, parse_lab_suite_json, parse_lab_suite_toml,
	parse_trial_record_json, suite_fingerprint, validate_report,
};
