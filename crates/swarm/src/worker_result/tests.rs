use super::*;

fn section(status: &str, summary: &str, findings: &[&str]) -> String {
	let findings_json = serde_json::to_string(findings).expect("findings serialize");
	format!(
		"Work done.\n\n{WORKER_RESULT_MARKER}\n```json\n{{\"status\":\"{status}\",\"summary\":\"{summary}\",\"findings\":{findings_json},\"changed_files\":[\"src/a.rs\"],\"verification\":\"cargo check ok\"}}\n```\n"
	)
}

#[test]
fn parses_the_last_marker_and_ignores_unknown_fields() {
	let stale = section("blocked", "stale attempt", &[]);
	let current = section(
		"complete",
		"implemented the parser",
		&["first finding", "second finding"],
	);
	let parsed =
		parse_structured_worker_result(&format!("{stale}\n{trailing}", trailing = current));
	assert_eq!(parsed.status, WorkerResultStatus::Complete);
	assert_eq!(parsed.summary, "implemented the parser");
	assert_eq!(parsed.findings, vec!["first finding", "second finding"]);
	assert_eq!(parsed.changed_files, vec!["src/a.rs"]);
	assert_eq!(parsed.verification, "cargo check ok");
}

#[test]
fn missing_fields_default_and_unknown_fields_are_ignored() {
	let raw = format!(
		"{WORKER_RESULT_MARKER}\n```json\n{{\"summary\":\"only summary\",\"future_field\":{{\"x\":1}}}}\n```"
	);
	let parsed = parse_structured_worker_result(&raw);
	assert_eq!(parsed.status, WorkerResultStatus::Complete);
	assert_eq!(parsed.summary, "only summary");
	assert!(parsed.findings.is_empty());
	assert!(parsed.changed_files.is_empty());
	assert!(parsed.verification.is_empty());
}

#[test]
fn invalid_json_and_missing_marker_fall_back_to_bounded_concise_summary() {
	let malformed =
		format!("Line one.\nLine two.\n{WORKER_RESULT_MARKER}\n```json\n{{broken\n```");
	let parsed = parse_structured_worker_result(&malformed);
	assert_eq!(parsed.status, WorkerResultStatus::Complete);
	assert_eq!(parsed.summary, "Line one. Line two.");
	assert!(parsed.findings.is_empty());

	let plain = format!("Plain result.\n{}", "x".repeat(5000));
	let parsed = parse_structured_worker_result(&plain);
	assert_eq!(
		parsed.summary,
		format!("Plain result. {}…", "x".repeat(225))
	);
	assert_eq!(parsed.summary.chars().count(), SUMMARY_MAX_CHARS);
	assert!(artifact_summary_for_raw("current summary") == "current summary");
}

#[test]
fn unicode_clipping_is_boundary_safe() {
	let clipped = clip_chars(&"🦀".repeat(200), 20);
	assert_eq!(clipped.chars().count(), 20);
	assert!(clipped.ends_with('…'));
	assert!(clipped.is_char_boundary(clipped.len()));
}

#[test]
fn oversized_lists_and_strings_are_bounded() {
	let findings = (0..20)
		.map(|i| format!("\"finding {i} {}\"", "λ".repeat(200)))
		.collect::<Vec<_>>()
		.join(",");
	let raw = format!(
		"{WORKER_RESULT_MARKER}\n```json\n{{\"status\":\"blocked\",\"summary\":\"{}\",\"findings\":[{}],\"changed_files\":[{}],\"verification\":\"{}\"}}\n```",
		"long ".repeat(200),
		findings,
		(0..30)
			.map(|i| format!("\"src/file-{i}.rs\""))
			.collect::<Vec<_>>()
			.join(","),
		"v".repeat(1000),
	);
	let parsed = parse_structured_worker_result(&raw);
	assert_eq!(parsed.status, WorkerResultStatus::Blocked);
	assert_eq!(parsed.summary.chars().count(), SUMMARY_MAX_CHARS);
	assert_eq!(parsed.findings.len(), LIST_MAX_ITEMS);
	assert!(
		parsed
			.findings
			.iter()
			.all(|f| f.chars().count() <= ITEM_MAX_CHARS)
	);
	assert_eq!(parsed.changed_files.len(), LIST_MAX_ITEMS);
	assert_eq!(parsed.verification.chars().count(), SUMMARY_MAX_CHARS);
	let artifact = parsed.artifact_summary();
	assert!(artifact.chars().count() <= ARTIFACT_SUMMARY_MAX_CHARS);
}

#[test]
fn malformed_fence_and_non_object_json_are_stripped_as_one_section() {
	let malformed_fence = format!(
		"Real line one.\nReal line two.\nReal line three.\n{WORKER_RESULT_MARKER}\n~~~json\n[\n  {{\"status\":\"blocked\",\"summary\":\"ignore me\"}},\n  \"bare string\",\n]\n```\n"
	);
	let parsed = parse_structured_worker_result(&malformed_fence);
	assert_eq!(parsed.status, WorkerResultStatus::Complete);
	assert_eq!(
		parsed.summary,
		"Real line one. Real line two. Real line three."
	);
	assert!(!parsed.summary.contains("ignore me"));
	assert!(!parsed.summary.contains("status"));

	let array_document = format!(
		"Human prose stays.\n{WORKER_RESULT_MARKER}\n```json\n[{{\"status\":\"blocked\"}}]\n```\ntrailing junk\n"
	);
	let parsed = parse_structured_worker_result(&array_document);
	assert_eq!(parsed.summary, "Human prose stays.");
	assert!(!parsed.summary.contains("trailing junk"));
}

#[test]
fn blocked_artifact_summary_states_blocked_status() {
	let artifact = parse_structured_worker_result(&section(
		"blocked",
		"needs a decision",
		&["check the fence"],
	))
	.artifact_summary();
	assert!(artifact.starts_with("status: blocked"), "{artifact}");
	assert!(artifact.contains("needs a decision"));
	assert!(artifact.contains("findings: check the fence"));
}

#[test]
fn marker_outside_the_scan_window_is_ignored() {
	let raw = format!(
		"Ancient result.\n{}{}",
		section("complete", "too far back", &[]),
		"filler line\n".repeat(4000)
	);
	let parsed = parse_structured_worker_result(&raw);
	assert!(parsed.summary.starts_with("Ancient result."));
	assert!(parsed.summary.chars().count() <= SUMMARY_MAX_CHARS);
}
