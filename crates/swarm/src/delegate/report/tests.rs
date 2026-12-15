use super::*;
use crate::delegate::COUNTER_TEST_LOCK;
use crate::delegate::state::SUBAGENT_RECORDS;

const IDS: [usize; 3] = [910_001, 910_002, 910_003];

fn fixture_record(id: usize) -> SubagentRecord {
	SubagentRecord {
		id,
		role: "polecat".to_string(),
		model: "test-model".to_string(),
		prompt: "SECRET_PROMPT_BODY do not echo me".to_string(),
		status: "completed".to_string(),
		elapsed_ms: 1500,
		turns_used: 2,
		max_turns: 8,
		tokens_used: 100,
		prompt_tokens: Some(70),
		completion_tokens: Some(30),
		cached_tokens: 10,
		cost_usd: 0.01,
		cost_reported: true,
		result: Some("short result".to_string()),
		..Default::default()
	}
}

fn install_records() {
	let mut guard = SUBAGENT_RECORDS.write().unwrap_or_else(|e| e.into_inner());
	guard.extend(IDS.into_iter().map(fixture_record));
}

fn remove_records() {
	let mut guard = SUBAGENT_RECORDS.write().unwrap_or_else(|e| e.into_inner());
	guard.retain(|record| !IDS.contains(&record.id));
}

#[test]
fn compact_human_status_keeps_pool_counts_and_bounded_table_rows() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	install_records();
	let compact = status(
		Some("all"),
		Some(2),
		ReportOptions {
			json_output: false,
			summary_only: true,
		},
	)
	.expect("compact status");
	assert!(compact.contains("Subagent Pool:"), "{compact}");
	assert!(compact.contains("ID   ROLE"), "{compact}");
	assert!(compact.contains("910003"), "{compact}");
	assert!(compact.contains("910002"), "{compact}");
	assert!(compact.contains("more matching records"), "{compact}");
	assert!(!compact.contains("SECRET_PROMPT"), "{compact}");

	let full = status(
		Some("all"),
		Some(2),
		ReportOptions {
			json_output: false,
			summary_only: false,
		},
	)
	.expect("full status");
	assert!(full.contains("SECRET_PROMPT"), "{full}");
	assert!(full.contains("MODEL"), "{full}");
	remove_records();
}

#[test]
fn compact_status_json_omits_prompt_and_reports_omissions() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	install_records();
	let compact = status(
		Some("completed"),
		Some(1),
		ReportOptions {
			json_output: true,
			summary_only: true,
		},
	)
	.expect("compact status JSON");
	let value: serde_json::Value = serde_json::from_str(&compact).expect("valid status JSON");
	assert!(value["pool"]["total"].as_u64().unwrap() >= 3);
	assert_eq!(value["tasks"].as_array().map(Vec::len), Some(1));
	assert!(value["omitted_count"].as_u64().unwrap() >= 2);
	assert!(!compact.contains("SECRET_PROMPT"), "{compact}");
	remove_records();
}

/// The status answers where a worker is and what the witness last said: the manifest carries
/// the worker's loop log from the `ooda` store and the record's last witness verdict, and
/// the human detail says both.
#[test]
fn a_status_carries_the_worker_s_loop_log_and_the_witness_s_last_verdict() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let id = 910_004;
	refinery_tools::ooda::run(
		&refinery_tools::ooda::OodaArgs {
			phase: "observe".to_string(),
			text: "the gate is red".to_string(),
		},
		&refinery_tools::run_state::RunOwner::Task(id),
	)
	.expect("the phase is recorded");
	refinery_tools::ooda::run(
		&refinery_tools::ooda::OodaArgs {
			phase: "orient".to_string(),
			text: "the lever is the only line that fits".to_string(),
		},
		&refinery_tools::run_state::RunOwner::Task(id),
	)
	.expect("the phase is recorded");
	let mut record = fixture_record(id);
	record.witness = Some("nudge: the same call three turns in a row".to_string());
	let manifest = SubagentManifest::from_record(&record);
	let logged = manifest
		.ooda
		.as_deref()
		.expect("the loop log is on the status");
	assert_eq!(
		logged, "task #910004: loop 1 holds observe, orient",
		"{logged}"
	);
	assert_eq!(
		manifest.witness.as_deref(),
		Some("nudge: the same call three turns in a row")
	);
	let detail = record_meta(&record);
	assert!(
		detail
			.iter()
			.any(|line| line.starts_with("ooda: task #910004")),
		"{detail:?}"
	);
	assert!(
		detail
			.iter()
			.any(|line| line.starts_with("witness: nudge:")),
		"{detail:?}"
	);
}
