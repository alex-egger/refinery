use refinery_swarm::change_spec::parse_change_spec;

use super::{SwarmWork, classify_swarm_work, proofpatch_payload, proofpatch_payload_with};

#[test]
fn proofpatch_run_compiles_to_deferred_create() {
	// The command reads its contract from the directory the process was started in, and refuses
	// one from outside it: the test hands it the fixture's text instead, read from the tree.
	let text = std::fs::read_to_string(
		refinery_base::WORKSPACE_ROOT.join("benchmarks/proofpatch/minimal.toml"),
	)
	.expect("the minimal contract");
	let payload =
		proofpatch_payload_with("run minimal.toml", |_| parse_change_spec(&text)).unwrap();
	assert_eq!(payload["dispatch"], true);
	assert_eq!(payload["tasks"][0]["contract"]["manual_landing"], true);
	assert!(matches!(
		classify_swarm_work("proofpatch", payload),
		SwarmWork::Deferred { .. }
	));
}

#[test]
fn proofpatch_rejects_ambiguous_invocation() {
	assert!(
		proofpatch_payload("")
			.unwrap_err()
			.to_string()
			.contains("Usage")
	);
	assert!(
		proofpatch_payload("create anything.toml")
			.unwrap_err()
			.to_string()
			.contains("Usage")
	);
}
