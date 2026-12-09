use super::*;

#[test]
fn caps_diagnostic_entries_chars_and_writes_overflow_log_pointer() {
	let entries: Vec<String> = (1..=20).map(|i| format!("diag {i}")).collect();
	let mut out = String::from("header");
	assert!(append_bounded_diagnostics_tracked(&mut out, &entries));
	assert!(out.contains("diag 15"));
	assert!(!out.contains("diag 16"));
	assert!(out.contains("(+5 more diagnostics omitted)"));

	// Char budget cap even when group count <= MAX_CHECK_DIAGNOSTICS
	let huge_entries: Vec<String> = (1..=5)
		.map(|i| format!("group-{i}: {}", "x".repeat(3_000)))
		.collect();
	let mut char_capped = String::from("header");
	assert!(append_bounded_diagnostics_tracked(
		&mut char_capped,
		&huge_entries
	));
	assert!(char_capped.contains("group-1:"));
	assert!(char_capped.contains("group-2:"));
	assert!(!char_capped.contains("group-5:"));
	assert!(char_capped.contains("more diagnostics omitted"));

	// Overflow log ring buffer writes complete output and returns path
	let tmp = env::temp_dir().join(format!(
		"loop_diag_overflow_{}_{}",
		std::process::id(),
		OVERFLOW_LOG_SEQ.fetch_add(1, Ordering::Relaxed)
	));
	let saved = persist_overflow_output_in(&tmp, "test", "complete raw stream\n").unwrap();
	assert!(saved.contains("cargo-test-"));
	let mut with_ptr = String::from("truncated body");
	append_overflow_pointer(&mut with_ptr, Some(&saved));
	assert!(with_ptr.contains("[complete output saved to:"));

	let long = "a".repeat(200);
	let trunc = truncate_middle(&long, 40);
	assert!(trunc.contains("[160 chars omitted]"));

	let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn a_filtered_run_is_green_on_the_targeted_badge_and_never_on_the_full_one() {
	let full = "cargo verify: ok (fmt ✓ · check ✓ · test ✓) [workspace verified ✓]";
	let targeted = "cargo verify (targeted `auth`): ok (fmt ✓ · targeted test ✓) [targeted verify ✓ — filtered subset only; run unfiltered `cargo_verify` for full verification]";

	// An unfiltered run is judged by the full-suite badge alone.
	assert!(verify_output_is_green(full, false));
	assert!(!verify_output_is_green(targeted, false));

	// A filtered run never carries the full-suite badge, so it is judged by the targeted one.
	assert!(verify_output_is_green(targeted, true));
	assert!(!verify_output_is_green(full, true));
}

#[test]
fn a_failed_run_is_never_green_whatever_the_badge_says() {
	let failed = "cargo verify: failed during `cargo fmt`\nerror: could not format";
	assert!(!verify_output_is_green(failed, false));
	assert!(!verify_output_is_green(failed, true));
	assert!(!verify_output_is_green("", false));
	assert!(!verify_output_is_green("", true));
}
