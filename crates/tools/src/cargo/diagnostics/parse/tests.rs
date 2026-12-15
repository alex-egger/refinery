use super::*;
use serde_json::json;

#[test]
fn deduplicates_cargo_json_diagnostics_and_attaches_workspace_line_anchors() {
	let msg = json!({
		"reason": "compiler-message",
		"message": {
			"level": "error",
			"message": "mismatched types",
			"code": { "code": "E0308" },
			"spans": [{
				"file_name": "src/lib.rs",
				"line_start": 10,
				"column_start": 5,
				"is_primary": true,
				"label": "expected `u32`, found `&str`"
			}],
			"children": [{
				"level": "help",
				"message": "try parsing into a number",
				"spans": []
			}]
		}
	})
	.to_string();

	let summary_noise = json!({
		"reason": "compiler-message",
		"message": {
			"level": "error",
			"message": "aborting due to 1 previous error",
			"code": null,
			"spans": [],
			"children": []
		}
	})
	.to_string();

	let stream = format!("{msg}\n{msg}\n{summary_noise}\n");
	let parsed = parse_cargo_json_diagnostics(&stream);

	assert_eq!(parsed.errors, 1);
	assert_eq!(parsed.warnings, 0);
	assert_eq!(parsed.entries.len(), 1);
	assert!(parsed.entries[0].contains("✗ error[E0308]: mismatched types"));
	assert!(parsed.entries[0].contains("--> src/lib.rs:10:5"));
	assert!(parsed.entries[0].contains("10#"));
	assert!(parsed.entries[0].contains("help: try parsing into a number"));
}

#[test]
fn groups_repeated_diagnostics_by_severity_code_and_file_preserving_line_hash_anchors_and_prioritizing_errors()
 {
	let mut frames = Vec::new();
	// Emit 5 warnings in src/lib.rs on lines 1..=5 first
	for line in 1..=5 {
		frames.push(
			json!({
				"reason": "compiler-message",
				"message": {
					"level": "warning",
					"message": "unused variable: `x`",
					"code": { "code": "unused_variables" },
					"spans": [{
						"file_name": "src/lib.rs",
						"line_start": line,
						"column_start": 1,
						"is_primary": true
					}],
					"children": []
				}
			})
			.to_string(),
		);
	}
	// Then emit 1 error in src/main.rs on line 1
	frames.push(
		json!({
			"reason": "compiler-message",
			"message": {
				"level": "error",
				"message": "cannot find value `missing`",
				"code": { "code": "E0425" },
				"spans": [{
					"file_name": "src/main.rs",
					"line_start": 1,
					"column_start": 1,
					"is_primary": true
				}],
				"children": []
			}
		})
		.to_string(),
	);

	let stream = frames.join("\n");
	let parsed = parse_cargo_json_diagnostics(&stream);

	assert_eq!(parsed.errors, 1);
	assert_eq!(parsed.warnings, 5);
	// 5 repeated warnings in src/lib.rs collapse into 1 grouped entry + 1 error entry = 2 groups!
	assert_eq!(parsed.entries.len(), 2);
	assert_eq!(parsed.omitted_samples, 2); // 5 - MAX_SAMPLES_PER_DIAG_GROUP (3)

	// Error group is ordered ahead of warning group!
	assert!(parsed.entries[0].contains("✗ error[E0425]"));
	assert!(parsed.entries[0].contains("1#"));

	// Grouped warning entry keeps header count, 3 live LINE#HASH anchors, and omitted lines summary.
	let warn_group = &parsed.entries[1];
	assert!(warn_group.contains(
		"⚠ warning[unused_variables]: unused variable: `x` (5 occurrences in src/lib.rs)"
	));
	assert!(warn_group.contains("1#"));
	assert!(warn_group.contains("2#"));
	assert!(warn_group.contains("3#"));
	assert!(!warn_group.contains("--> src/lib.rs:4:1"));
	assert!(warn_group.contains("(+2 more in src/lib.rs at lines 4, 5)"));
}

#[test]
fn parses_multi_suite_cargo_test_totals_failed_names_and_capped_panic_anchors() {
	let mut stdout = String::from(
			"\
running 12 tests
test alpha::ok_one ... ok
test alpha::broken_first ... FAILED
test beta::broken_second ... FAILED
test result: ok. 12 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s

running 3 tests
test result: FAILED. 2 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
",
		);
	for line_no in 1..=11 {
		stdout.push_str(&format!(
			"thread 'case_{line_no}' panicked at src/lib.rs:{line_no}:5:\nassertion failed\n"
		));
	}

	let summary = parse_test_summary(&stdout);
	assert_eq!(summary.suites, 2);
	assert_eq!(summary.passed, 14);
	assert_eq!(summary.failed, 2);
	assert_eq!(summary.ignored, 1);

	let (failed_names, omitted_names) = extract_failed_test_names(&stdout);
	assert_eq!(
		failed_names,
		vec![
			"alpha::broken_first".to_string(),
			"beta::broken_second".to_string()
		]
	);
	assert_eq!(omitted_names, 0);

	let (anchors, omitted_panics) = extract_panic_anchors_summary(&stdout);
	assert_eq!(anchors.len(), MAX_PANIC_ANCHORS);
	assert_eq!(omitted_panics, 3); // lines 1..=11 in src/lib.rs -> 11 unique > 8
	assert!(anchors[0].contains("--> src/lib.rs:1"));
	assert!(anchors[0].contains("1#"));
}

/// The tests a run executed are counted from cargo's own `running N tests` line per test
/// binary, in the plural and the singular, across every binary the workspace runs. A filter
/// that matches nothing reports exit 0 with this count at zero.
#[test]
fn the_tests_a_run_executed_are_counted_from_the_running_lines() {
	let stdout = "\
running 12 tests
test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s

running 1 test
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

Doc-tests demo
running 2 tests
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s
";
	let summary = parse_test_summary(stdout);
	assert_eq!(summary.ran, 15, "{summary:?}");
	assert_eq!(summary.suites, 3);

	let matched_nothing = parse_test_summary(
		"\
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out; finished in 0.00s

Doc-tests demo
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
",
	);
	assert_eq!(matched_nothing.ran, 0, "{matched_nothing:?}");
	assert_eq!(matched_nothing.suites, 2, "{matched_nothing:?}");
}
