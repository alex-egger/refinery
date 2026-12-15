//! ProofPatch contract, evidence, and deterministic benchmark tests.

use std::path::PathBuf;

use super::bench::run_contract_bench_from_raw;
use super::evidence::evidence_report;
use refinery_swarm::change_spec::{ChangeSpec, parse_change_spec};
use refinery_swarm::convoy::{Convoy, ConvoyTaskStatus};

/// The contract benches' fixtures. `WORKSPACE_ROOT` is the repository's root for a test binary
/// that runs in a crate's folder.
fn suite_root() -> PathBuf {
	refinery_tools::workspace::WORKSPACE_ROOT.join("benchmarks/proofpatch")
}

const MINIMAL: &str = r#"
schema_version = 1
title = "Repair parser"
goal = "Upgrade the parser and repair all breaking call sites"
allowed_paths = ["src/parser", "tests/parser"]
allow_host_commit = false
max_turns = 120
[acceptance]
test_filter = "parser::tests"
"#;

fn parsed_spec() -> ChangeSpec {
	parse_change_spec(MINIMAL).expect("minimal spec")
}
fn awaiting() -> Convoy {
	serde_json::from_str(include_str!(
		"../../../../benchmarks/proofpatch/awaiting.json"
	))
	.expect("awaiting fixture")
}
fn landed() -> Convoy {
	serde_json::from_str(include_str!(
		"../../../../benchmarks/proofpatch/landed.json"
	))
	.expect("landed fixture")
}

#[test]
fn ready_manual_branch_awaits_operator_landing() {
	let convoy = awaiting();
	assert_eq!(convoy.tasks[0].status, ConvoyTaskStatus::ReadyForRefinery);
	let report = evidence_report(&convoy, Some(&parsed_spec())).unwrap();
	assert_eq!(report.status, "awaiting_landing_approval");
	assert!(!report.landed);
	assert!(!report.verified);
	assert_eq!(report.tasks.len(), 1);
	assert!(report.tasks[0].contract.manual_landing);
}

#[test]
fn worker_receipt_alone_is_not_verified() {
	let mut convoy = awaiting();
	convoy.tasks[0].status = ConvoyTaskStatus::Completed;
	let report = evidence_report(&convoy, Some(&parsed_spec())).unwrap();
	assert_eq!(report.status, "completed_unverified");
	assert!(!report.landed);
	assert!(!report.verified);
}

#[test]
fn landed_receipt_and_matching_spec_verify() {
	let report = evidence_report(&landed(), Some(&parsed_spec())).unwrap();
	assert_eq!(report.status, "landed");
	assert!(report.landed && report.verified && !report.scope_checked);
	assert_eq!(report.observed_duration_secs, Some(40));
	assert_eq!(
		report.spec.as_ref().unwrap().fingerprint_algorithm,
		"fnv1a64 (non-cryptographic)"
	);
}

#[test]
fn evidence_without_spec_is_explicitly_unbound() {
	let report = evidence_report(&landed(), None).unwrap();
	assert!(report.landed);
	assert!(!report.verified);
	assert!(report.spec.is_none());
}

#[test]
fn mismatched_spec_cannot_verify_landed_work() {
	let mut different = parsed_spec();
	different.allowed_paths = vec!["src/other".into()];
	let report = evidence_report(&landed(), Some(&different)).unwrap();
	assert!(report.landed);
	assert!(!report.verified);
	assert_eq!(
		report.spec.as_ref().map(|binding| binding.matches_convoy),
		Some(false)
	);
}

#[test]
fn committed_contract_benchmark_passes() {
	let report = run_contract_bench_from_raw(
		&suite_root(),
		include_str!("../../../../benchmarks/proofpatch/suite.toml"),
	)
	.unwrap();
	assert_eq!(report.total, 5);
	assert!(report.passed);
	assert_eq!(report.failed_cases, 0);
	assert!(report.outcomes.iter().all(|case| case.cost_usd == 0));
	let case = |id: &str| {
		report
			.outcomes
			.iter()
			.find(|case| case.case_id == id)
			.unwrap_or_else(|| {
				panic!(
					"missing {id}; got {:?}",
					report
						.outcomes
						.iter()
						.map(|case| case.case_id.as_str())
						.collect::<Vec<_>>()
				)
			})
	};
	assert!(case("reject-unenforced-budget").passed);
	assert_eq!(
		case("evidence-awaiting-approval").status.as_deref(),
		Some("awaiting_landing_approval")
	);
	assert_eq!(case("evidence-awaiting-approval").verified, Some(false));
	assert_eq!(case("evidence-landed-and-bound").verified, Some(true));
}

#[test]
fn contract_benchmark_reports_failed_expectations_without_panicking() {
	let raw = r#"
schema_version = 1
name = "deliberate-failure"
[[cases]]
id = "awaiting-cannot-be-verified"
operation = "evidence"
spec = "minimal.toml"
convoy = "awaiting.json"
expected_status = "awaiting_landing_approval"
expected_verified = true
"#;
	let report = run_contract_bench_from_raw(&suite_root(), raw)
		.expect("benchmark executes failed expectations");
	assert!(!report.passed);
	assert_eq!(report.failed_cases, 1);
	assert_eq!(report.outcomes[0].verified, Some(false));
	assert!(report.outcomes[0].diagnostic.contains("expected verified"));
}

#[test]
fn expected_failure_requires_a_specific_diagnostic() {
	let raw = r#"
schema_version = 1
name = "fail-closed-negative-case"
[[cases]]
id = "cannot-accept-any-error"
operation = "compile"
spec = "invalid.toml"
expect_success = false
"#;
	let error = run_contract_bench_from_raw(&suite_root(), raw)
		.expect_err("an unrestricted expected failure must be rejected");
	assert!(
		error
			.to_string()
			.contains("requires non-empty error_contains")
	);
}
