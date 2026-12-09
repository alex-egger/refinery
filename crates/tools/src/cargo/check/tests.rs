use super::*;

#[test]
fn test_compile_failure_requires_failed_run_without_suites_and_with_diagnostics() {
	let mut report = ParsedCheckReport::default();
	let summary = TestRunSummary::default();
	assert!(!is_test_compile_failure(true, &summary, &report));
	assert!(!is_test_compile_failure(false, &summary, &report));

	report.errors = 1;
	report.entries.push("✗ error: mismatched types".to_string());
	assert!(is_test_compile_failure(false, &summary, &report));

	let suites_ran = TestRunSummary {
		suites: 1,
		passed: 3,
		..Default::default()
	};
	assert!(!is_test_compile_failure(false, &suites_ran, &report));

	let warnings_only = ParsedCheckReport {
		warnings: 2,
		..Default::default()
	};
	assert!(!is_test_compile_failure(false, &summary, &warnings_only));
}

#[test]
fn fused_stream_yields_both_json_warnings_and_test_summary() {
	let warning = serde_json::json!({
		"reason": "compiler-message",
		"message": {
			"level": "warning",
			"message": "unused variable: `x`",
			"code": { "code": "unused_variables" },
			"spans": [{
				"file_name": "src/lib.rs",
				"line_start": 1,
				"column_start": 1,
				"is_primary": true
			}],
			"children": []
		}
	})
	.to_string();
	let stdout = format!(
		"{warning}\nrunning 1 test\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
	);

	let report = parse_cargo_json_diagnostics(&stdout);
	let summary = parse_test_summary(&stdout);
	assert_eq!(report.errors, 0);
	assert_eq!(report.warnings, 1);
	assert_eq!(report.entries.len(), 1);
	assert_eq!(summary.suites, 1);
	assert_eq!(summary.passed, 1);
	assert!(!is_test_compile_failure(false, &summary, &report));
	let check_output = format_check_output("cargo check", true, &report, "");
	assert!(check_output.starts_with("cargo check: ok (0 errors, 1 warning)"));
	assert!(check_output.contains(report.entries[0].as_str()));
}

#[test]
fn fused_compile_error_stream_is_classified_as_a_check_failure() {
	let error = serde_json::json!({
		"reason": "compiler-message",
		"message": {
			"level": "error",
			"message": "mismatched types",
			"code": { "code": "E0308" },
			"spans": [{
				"file_name": "src/lib.rs",
				"line_start": 1,
				"column_start": 1,
				"is_primary": true
			}],
			"children": []
		}
	})
	.to_string();
	let stdout = format!("{error}\nerror: could not compile `demo`\n");

	let report = parse_cargo_json_diagnostics(&stdout);
	let summary = parse_test_summary(&stdout);
	assert_eq!(report.errors, 1);
	assert_eq!(summary.suites, 0);
	assert!(is_test_compile_failure(false, &summary, &report));

	let rendered = format_check_output("cargo check", false, &report, "cargo failed");
	assert!(rendered.starts_with("cargo check: failed"));
	assert!(rendered.contains("mismatched types"));
	assert!(!rendered.contains("[workspace verified ✓]"));
}

#[test]
fn shared_test_renderer_includes_failed_names_panic_anchors_stdout_and_stderr_on_failure() {
	let stdout = "\
running 1 test
thread 'demo' panicked at src/lib.rs:1:1:
assertion failed
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s";
	let stderr = "test binary exited with code 101";
	let summary = parse_test_summary(stdout);

	let rendered = render_test_output(false, false, &summary, stdout, stderr);
	assert!(rendered.contains("cargo test: failed (0 passed, 1 failed, 0 ignored)"));
	assert!(rendered.contains("failed tests: demo"));
	assert!(rendered.contains("--- panic anchors ---"));
	assert!(rendered.contains("src/lib.rs:1"));
	assert!(rendered.contains("1#"));
	assert!(rendered.contains("--- stdout ---"));
	assert!(rendered.contains("assertion failed"));
	assert!(rendered.contains("--- stderr ---"));
	assert!(rendered.contains(stderr));
	assert!(!rendered.contains("[workspace verified ✓]"));

	let ok_rendered = render_test_output(true, false, &summary, stdout, stderr);
	assert!(!ok_rendered.contains("--- stdout ---"));
	assert!(!ok_rendered.contains("--- stderr ---"));
}
