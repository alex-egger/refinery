use super::*;

#[test]
fn verification_gate_prompt_pinpoints_missing_stage() {
	let both = build_verification_gate_prompt(&["src/lib.rs".to_string()], false, false);
	assert!(both.contains("cargo_verify"));
	assert!(both.contains("src/lib.rs"));

	let test_only = build_verification_gate_prompt(&["src/main.rs".to_string()], true, false);
	assert!(test_only.contains("cargo_test"));
	assert!(!test_only.contains("cargo_check"));

	let check_only = build_verification_gate_prompt(&["Cargo.toml".to_string()], false, true);
	assert!(check_only.contains("cargo_check"));
	assert!(check_only.contains("Cargo.toml"));

	let green = build_verification_gate_prompt(&["build.rs".to_string()], true, true);
	assert!(green.contains("cargo_verify"));
}
