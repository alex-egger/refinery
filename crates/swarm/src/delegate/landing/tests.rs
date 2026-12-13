use super::validate_landing_outcome;
use crate::refinery::RefineryOutcome;

fn outcome(fast_forwarded_host: bool) -> RefineryOutcome {
	RefineryOutcome {
		merged_branches: vec!["loop/task-1".into()],
		merged_commit: Some("abc123".into()),
		failed_branches: Vec::new(),
		fast_forwarded_host,
		summary: "test outcome".into(),
	}
}

#[test]
fn landing_requires_a_real_host_fast_forward() {
	let error = validate_landing_outcome(&outcome(false)).expect_err("must refuse");
	assert!(error.to_string().contains("did not fast-forward"));
}

#[test]
fn landing_accepts_a_verified_fast_forward() {
	assert_eq!(validate_landing_outcome(&outcome(true)).unwrap(), "abc123");
}
