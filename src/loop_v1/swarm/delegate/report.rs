//! Human-readable and structured JSON formatting for delegation results, pool status, and enqueue confirmations.

use std::time::Duration;

use crate::loop_v1::swarm::worker_result::{StructuredWorkerResult, concise_summary};
use crate::loop_v1::tools::workspace::WorkerVerificationEvidence;
use rig::tool::ToolExecutionError;
use serde::Serialize;

use super::runner::SubagentExecReport;
use super::state::{
	SubagentRecord, active_subagent_count, completed_subagent_count, failed_subagent_count,
	get_subagent_record, queued_subagent_count, select_subagent_records,
	subagent_record_count,
};

const JSON_SUMMARY_MAX_CHARS: usize = 240;
const HUMAN_SUMMARY_MAX_CHARS: usize = 240;

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ReportOptions {
	pub(super) json_output: bool,
	pub(super) summary_only: bool,
}

/// Concise structured manifest for a single subagent task.
///
/// Intentionally omits multi-kilobyte raw prose so orchestrators can inspect structured status,
/// scope, git revisions, changed/off-scope files, and cached token telemetry without blowing up
/// context; full raw output remains retrievable via default `delegate_task(action: 'result', task_id)`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct SubagentManifest {
	pub id: usize,
	pub role: String,
	pub model: String,
	pub status: String,
	pub delivery_state: String,
	pub verification: WorkerVerificationEvidence,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub landed_revision: Option<String>,
	pub background: bool,
	pub elapsed_ms: u64,
	pub turns_used: usize,
	pub max_turns: usize,
	pub tokens_used: u64,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub prompt_tokens: Option<u64>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub completion_tokens: Option<u64>,
	pub cached_tokens: u64,
	pub cost_usd: f64,
	pub cost_reported: bool,
	pub retries: u32,
	pub owns: Vec<String>,
	pub reads: Vec<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub branch: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub worktree: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub base_revision: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub head_revision: Option<String>,
	pub changed_files: Vec<String>,
	pub off_scope_files: Vec<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub diff_stat: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub budget_exhausted: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub stop_reason: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub summary: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub structured: Option<StructuredWorkerResult>,
	pub output_chars: usize,
	pub raw_output_available: bool,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,
}

#[derive(Debug, Serialize)]
struct PoolCounts {
	total: usize,
	running: usize,
	queued: usize,
	completed: usize,
	failed: usize,
}

#[derive(Debug, Serialize)]
struct PoolStatusManifest {
	pool: PoolCounts,
	#[serde(skip_serializing_if = "Option::is_none")]
	tasks: Option<Vec<SubagentManifest>>,
	#[serde(skip_serializing_if = "is_zero")]
	omitted_count: usize,
}

const fn is_zero(value: &usize) -> bool {
	*value == 0
}

#[derive(Debug, Serialize)]
struct BatchEnqueueManifest {
	mode: &'static str,
	task_ids: Vec<usize>,
	tasks: Vec<SubagentManifest>,
}

#[derive(Debug, Serialize)]
struct ParallelBatchEntry {
	index: usize,
	#[serde(skip_serializing_if = "Option::is_none")]
	task: Option<SubagentManifest>,
	#[serde(skip_serializing_if = "Option::is_none")]
	error: Option<String>,
}

#[derive(Debug, Serialize)]
struct ParallelBatchManifest {
	mode: &'static str,
	task_count: usize,
	elapsed_ms: u64,
	tasks: Vec<ParallelBatchEntry>,
}

/// One subagent's outcome in a parallel delegation batch.
pub(super) type ParallelSubagentResult =
	(usize, Result<SubagentExecReport, ToolExecutionError>);

impl SubagentManifest {
	pub(crate) fn from_record(r: &SubagentRecord) -> Self {
		let output_chars = r.result.as_deref().map_or(0, |s| s.chars().count());
		let structured = r.structured();
		let summary = structured
			.as_ref()
			.map(StructuredWorkerResult::bounded_summary)
			.filter(|s| !s.is_empty())
			.or_else(|| {
				r.result
					.as_deref()
					.map(|res| concise_summary(res, JSON_SUMMARY_MAX_CHARS))
					.filter(|s| !s.is_empty())
			});
		Self {
			id: r.id,
			role: r.role.clone(),
			model: r.model.clone(),
			status: r.status.clone(),
			delivery_state: r.delivery_state().to_string(),
			verification: r.verification.clone(),
			landed_revision: r.landed_revision.clone(),
			background: r.background,
			elapsed_ms: r.elapsed_ms,
			turns_used: r.turns_used,
			max_turns: r.max_turns,
			tokens_used: r.tokens_used,
			prompt_tokens: r.prompt_tokens,
			completion_tokens: r.completion_tokens,
			cached_tokens: r.cached_tokens,
			cost_usd: r.cost_usd,
			cost_reported: r.cost_reported || r.cost_usd > 0.0,
			retries: r.retries,
			owns: r.owns.clone(),
			reads: r.reads.clone(),
			branch: r.branch.clone(),
			worktree: r.worktree.clone(),
			base_revision: r.base_revision.clone(),
			head_revision: r.head_revision.clone(),
			changed_files: r.changed_files.clone(),
			off_scope_files: r.off_scope_files.clone(),
			diff_stat: r.diff_stat.clone(),
			budget_exhausted: r.budget_exhausted.clone(),
			stop_reason: r
				.budget_exhausted
				.as_ref()
				.map(|_| "budget_exhausted".to_string())
				.or_else(|| {
					matches!(r.status.as_str(), "completed" | "failed" | "cancelled")
						.then(|| r.status.clone())
				}),
			summary,
			structured,
			output_chars,
			raw_output_available: r.result.is_some(),
			error: r.error.clone(),
		}
	}
}

fn to_pretty_json<T: Serialize>(value: &T) -> Result<String, ToolExecutionError> {
	serde_json::to_string_pretty(value).map_err(|e| {
		ToolExecutionError::other(format!("failed to serialize delegate JSON: {e}"))
	})
}

pub(super) fn record_meta(r: &SubagentRecord) -> Vec<String> {
	let prompt = r
		.prompt_tokens
		.map(|value| value.to_string())
		.unwrap_or_else(|| "?".to_string());
	let completion = r
		.completion_tokens
		.map(|value| value.to_string())
		.unwrap_or_else(|| "?".to_string());
	let spend = if r.cost_reported || r.cost_usd > 0.0 {
		format!("spend: ${:.5}", r.cost_usd)
	} else {
		"spend: unavailable".to_string()
	};
	let mut meta = vec![
		format!("status: {}", r.status),
		format!("turns: {}/{}", r.turns_used, r.max_turns),
		format!(
			"tokens: {} (prompt: {prompt} · completion: {completion} · cached: {})",
			r.tokens_used, r.cached_tokens
		),
		spend,
	];
	if r.retries > 0 {
		meta.push(format!("retries: {}", r.retries));
	}
	if let Some(budget) = &r.budget_exhausted {
		meta.push(format!("stop: budget_exhausted · budget: {budget}"));
	}
	meta
}

fn render_human_record_summary(r: &SubagentRecord) -> String {
	let meta = record_meta(r);
	let mut lines = vec![format!(
		"Subagent #{} ({} · {} · {})",
		r.id,
		r.role,
		r.model,
		meta.join(" · ")
	)];
	if !r.owns.is_empty() {
		lines.push(format!("  owns: {}", r.owns.join(", ")));
	}
	if let Some(head) = &r.head_revision {
		let base_short = r
			.base_revision
			.as_deref()
			.map(|b| b.chars().take(12).collect::<String>())
			.unwrap_or_else(|| "none".to_string());
		let head_short: String = head.chars().take(12).collect();
		lines.push(format!("  revisions: {base_short} -> {head_short}"));
	}
	if !r.changed_files.is_empty() {
		lines.push(format!("  changed_files: {}", r.changed_files.join(", ")));
	}
	if !r.off_scope_files.is_empty() {
		lines.push(format!(
			"  off_scope_files: {}",
			r.off_scope_files.join(", ")
		));
	}
	if let Some(res) = &r.result {
		let structured = r.structured();
		let (status_note, preview) = match &structured {
			Some(structured) => {
				let bounded = structured.bounded_summary();
				let preview = if bounded.is_empty() {
					concise_summary(res, HUMAN_SUMMARY_MAX_CHARS)
				} else {
					bounded
				};
				(
					format!(" (result: {})", structured.status.as_str()),
					preview,
				)
			}
			None => (String::new(), concise_summary(res, HUMAN_SUMMARY_MAX_CHARS)),
		};
		lines.push(format!("  summary:{status_note} {preview}"));
		if let Some(structured) = &structured {
			if !structured.findings.is_empty() {
				let findings = structured
					.findings
					.iter()
					.take(3)
					.map(|item| concise_summary(item, HUMAN_SUMMARY_MAX_CHARS))
					.collect::<Vec<_>>()
					.join("; ");
				lines.push(format!("  findings: {findings}"));
			}
			if !structured.verification.trim().is_empty() {
				lines.push(format!(
					"  verification: {}",
					concise_summary(&structured.verification, HUMAN_SUMMARY_MAX_CHARS)
				));
			}
		}
		lines.push(format!(
			"  (raw output: {} chars — use `delegate_task(action: 'result', task_id: {})` for full output)",
			res.chars().count(),
			r.id
		));
	} else if let Some(err) = &r.error {
		lines.push(format!("  error: {err}"));
	}
	lines.join("\n")
}

pub(super) fn result(id: usize, opts: ReportOptions) -> Result<String, ToolExecutionError> {
	let Some(r) = get_subagent_record(id) else {
		return Err(ToolExecutionError::other(format!(
			"subagent task #{id} not found"
		)));
	};

	if opts.json_output {
		let manifest = SubagentManifest::from_record(&r);
		return to_pretty_json(&manifest);
	}

	if opts.summary_only {
		return Ok(render_human_record_summary(&r));
	}

	let meta = record_meta(&r).join(" · ");
	if let Some(res) = r.result {
		Ok(format!(
			"--- Result for Subagent #{id} ({} · {} · {meta}) ---\n{res}",
			r.role, r.model
		))
	} else if let Some(err) = r.error {
		Ok(format!(
			"--- Subagent #{id} Failed ({meta}) ---\nError: {err}"
		))
	} else {
		Ok(format!(
			"Subagent #{id} is currently in '{}' state (turns: {}/{}, elapsed: {:.1}s)",
			r.status,
			r.turns_used,
			r.max_turns,
			(r.elapsed_ms as f64) / 1000.0
		))
	}
}

pub(super) fn status(
	status_filter: Option<&str>,
	limit: Option<usize>,
	opts: ReportOptions,
) -> Result<String, ToolExecutionError> {
	let active = active_subagent_count();
	let queued = queued_subagent_count();
	let completed = completed_subagent_count();
	let failed = failed_subagent_count();
	let total = subagent_record_count();

	let filter = status_filter.unwrap_or("all");
	// Compact views stay bounded by default; the detail escape hatch retains the old cap.
	let limit = if opts.summary_only {
		limit.unwrap_or(10).clamp(1, 20)
	} else {
		limit.unwrap_or(15).clamp(1, 100)
	};
	let (matched, selected) = select_subagent_records(
		|r| match filter {
			"running" => r.status == "running",
			"queued" => r.status == "queued",
			"completed" => r.status == "completed",
			"failed" => r.status == "failed",
			"cancelled" => r.status == "cancelled",
			_ => true,
		},
		limit,
	);
	let omitted = matched.saturating_sub(selected.len());

	if opts.json_output {
		return to_pretty_json(&PoolStatusManifest {
			pool: PoolCounts {
				total,
				running: active,
				queued,
				completed,
				failed,
			},
			tasks: Some(
				selected
					.into_iter()
					.map(|r| SubagentManifest::from_record(&r))
					.collect(),
			),
			omitted_count: omitted,
		});
	}

	let pool_header = format!(
		"Subagent Pool: {total} total ({active} running · {queued} queued · {completed} completed · {failed} failed)"
	);
	let mut lines = vec![pool_header];
	if selected.is_empty() {
		lines.push("no matching subagents found".to_string());
		return Ok(lines.join("\n"));
	}

	if opts.summary_only {
		// Keep the bounded task table and pool counts: compact must not become header-only.
		lines.push("ID   ROLE       STATUS      TURNS     DURATION".to_string());
		for r in &selected {
			lines.push(format!(
				"{:<4} {:<10} {:<11} {:<9} {:<10}",
				r.id,
				r.role,
				r.status,
				format!("{}/{}", r.turns_used, r.max_turns),
				format!("{:.1}s", (r.elapsed_ms as f64) / 1000.0)
			));
		}
	} else {
		lines.push(
			"ID   ROLE       MODEL             STATUS      TURNS     SPEND      DURATION   PROMPT"
				.to_string(),
		);
		for r in &selected {
			let preview = r.prompt.lines().next().unwrap_or("").trim();
			let preview_clipped: String = preview.chars().take(36).collect();
			lines.push(format!(
				"{:<4} {:<10} {:<17} {:<11} {:<9} {:<10} {:<10} {}",
				r.id,
				r.role,
				r.model,
				r.status,
				format!("{}/{}", r.turns_used, r.max_turns),
				format!("${:.4}", r.cost_usd),
				format!("{:.1}s", (r.elapsed_ms as f64) / 1000.0),
				preview_clipped
			));
		}
	}
	if omitted > 0 {
		lines.push(format!("... and {omitted} more matching records"));
	}
	Ok(lines.join("\n"))
}

pub(super) fn background_batch(
	task_ids: &[usize],
	opts: ReportOptions,
) -> Result<String, ToolExecutionError> {
	if opts.json_output {
		let tasks = task_ids
			.iter()
			.filter_map(|&id| {
				get_subagent_record(id).map(|r| SubagentManifest::from_record(&r))
			})
			.collect();
		return to_pretty_json(&BatchEnqueueManifest {
			mode: "background",
			task_ids: task_ids.to_vec(),
			tasks,
		});
	}

	let count = task_ids.len();
	let id_range = if count == 1 {
		format!("#{}", task_ids[0])
	} else {
		format!("#{}..#{}", task_ids[0], task_ids[count - 1])
	};
	if opts.summary_only {
		return Ok(format!(
			"Enqueued {count} background subagent task(s) [{id_range}]."
		));
	}
	Ok(format!(
		"Enqueued {count} background subagent task(s) [{id_range}].\n\
		 Workers are executing concurrently in the background pool (concurrency limit: 32).\n\
		 Use `delegate_task(action: 'list' | 'result' | 'steer' | 'cancel')` or TUI `/tasks` to monitor and control."
	))
}

pub(super) fn background_single(
	task_id: usize,
	opts: ReportOptions,
) -> Result<String, ToolExecutionError> {
	if opts.json_output {
		let tasks = get_subagent_record(task_id)
			.map(|r| vec![SubagentManifest::from_record(&r)])
			.unwrap_or_default();
		return to_pretty_json(&BatchEnqueueManifest {
			mode: "background",
			task_ids: vec![task_id],
			tasks,
		});
	}
	if opts.summary_only {
		return Ok(format!("Enqueued background subagent task #{task_id}."));
	}
	Ok(format!(
		"Enqueued background subagent task #{task_id}.\n\
		 The worker is running asynchronously in the background pool.\n\
		 Use `delegate_task(action: 'result', task_id: {task_id})` or TUI `/tasks` to inspect."
	))
}

pub(super) fn parallel_report(
	task_count: usize,
	duration: Duration,
	results: Vec<ParallelSubagentResult>,
	opts: ReportOptions,
) -> Result<String, ToolExecutionError> {
	if opts.json_output {
		let entries = results
			.into_iter()
			.map(|(index, res)| match res {
				Ok(exec) => ParallelBatchEntry {
					index,
					task: get_subagent_record(exec.task_id)
						.map(|r| SubagentManifest::from_record(&r)),
					error: None,
				},
				Err(err) => ParallelBatchEntry {
					index,
					task: None,
					error: Some(err.to_string()),
				},
			})
			.collect();
		return to_pretty_json(&ParallelBatchManifest {
			mode: "parallel",
			task_count,
			elapsed_ms: duration.as_millis() as u64,
			tasks: entries,
		});
	}

	let mut report = Vec::new();
	report.push(format!(
		"=== Parallel Delegation Report ({} subagents completed in {:.2?}) ===",
		task_count, duration
	));

	for (num, res) in results {
		match res {
			Ok(exec) => {
				if opts.summary_only {
					if let Some(rec) = get_subagent_record(exec.task_id) {
						report.push(render_human_record_summary(&rec));
					} else {
						let preview = concise_summary(&exec.output, HUMAN_SUMMARY_MAX_CHARS);
						report.push(format!(
							"Subagent #{} ({} · {}): {preview}",
							exec.task_id, exec.role, exec.model
						));
					}
				} else {
					let telemetry = get_subagent_record(exec.task_id)
						.map(|record| format!(" · {}", record_meta(&record).join(" · ")))
						.unwrap_or_default();
					report.push(format!(
						"\n--- Subagent #{} ({} · {}{telemetry}) ---\n{}",
						num,
						exec.role,
						exec.model,
						exec.output.trim()
					));
				}
			}
			Err(err) => {
				report.push(format!(
					"\n--- Subagent #{} (FAILED) ---\nError: {}",
					num, err
				));
			}
		}
	}
	Ok(report.join("\n"))
}

pub(super) fn single_result(
	exec: &SubagentExecReport,
	elapsed: Duration,
	opts: ReportOptions,
) -> Result<String, ToolExecutionError> {
	if opts.json_output
		&& let Some(rec) = get_subagent_record(exec.task_id)
	{
		return to_pretty_json(&SubagentManifest::from_record(&rec));
	}
	if opts.summary_only {
		if let Some(rec) = get_subagent_record(exec.task_id) {
			return Ok(render_human_record_summary(&rec));
		}
		let preview = concise_summary(&exec.output, HUMAN_SUMMARY_MAX_CHARS);
		return Ok(format!(
			"[subagent #{} ({} · {}) completed in {:.2?}]: {preview}",
			exec.task_id, exec.role, exec.model, elapsed
		));
	}
	let telemetry = get_subagent_record(exec.task_id)
		.map(|record| format!(" · {}", record_meta(&record).join(" · ")))
		.unwrap_or_default();
	Ok(format!(
		"[subagent ({} · {}) completed in {:.2?}{telemetry}]:\n\n{}",
		exec.role,
		exec.model,
		elapsed,
		exec.output.trim()
	))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::swarm::delegate::COUNTER_TEST_LOCK;
	use crate::loop_v1::swarm::delegate::state::SUBAGENT_RECORDS;

	const IDS: [usize; 3] = [910_001, 910_002, 910_003];

	fn fixture_record(id: usize) -> SubagentRecord {
		SubagentRecord {
			id,
			role: "polecat".to_string(),
			model: "test-model".to_string(),
			prompt: "SECRET_PROMPT_BODY do not echo me".to_string(),
			status: "completed".to_string(),
			background: false,
			interactive_session: None,
			elapsed_ms: 1500,
			turns_used: 2,
			max_turns: 8,
			tokens_used: 100,
			prompt_tokens: Some(70),
			completion_tokens: Some(30),
			cached_tokens: 10,
			cost_usd: 0.01,
			cost_reported: true,
			retries: 0,
			budget_exhausted: None,
			result: Some("short result".to_string()),
			structured: None,
			error: None,
			steering_notes: Vec::new(),
			owns: Vec::new(),
			reads: Vec::new(),
			branch: None,
			worktree: None,
			base_revision: None,
			head_revision: None,
			changed_files: Vec::new(),
			off_scope_files: Vec::new(),
			diff_stat: None,
			verification: Default::default(),
			landed_revision: None,
			required_tools: Vec::new(),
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
		let value: serde_json::Value =
			serde_json::from_str(&compact).expect("valid status JSON");
		assert!(value["pool"]["total"].as_u64().unwrap() >= 3);
		assert_eq!(value["tasks"].as_array().map(Vec::len), Some(1));
		assert!(value["omitted_count"].as_u64().unwrap() >= 2);
		assert!(!compact.contains("SECRET_PROMPT"), "{compact}");
		remove_records();
	}
}
