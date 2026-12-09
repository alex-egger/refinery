use super::{SwarmWork, classify_swarm_work, proofpatch_payload};

#[test]
fn proofpatch_run_compiles_to_deferred_create() {
	let payload = proofpatch_payload("run benchmarks/proofpatch/minimal.toml").unwrap();
	assert_eq!(payload["dispatch"], true);
	assert_eq!(payload["tasks"][0]["contract"]["manual_landing"], true);
	assert!(matches!(
		classify_swarm_work("proofpatch", payload),
		SwarmWork::Deferred { .. }
	));
}

#[test]
fn proofpatch_rejects_ambiguous_invocation() {
	assert!(proofpatch_payload("").unwrap_err().contains("Usage"));
	assert!(
		proofpatch_payload("create anything.toml")
			.unwrap_err()
			.contains("Usage")
	);
}
