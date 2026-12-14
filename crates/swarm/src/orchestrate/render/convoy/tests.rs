use super::*;
use crate::{
	EvidenceKind, EvidenceReceipt,
	convoy::{Convoy, ConvoyTask, ConvoyTaskStatus},
};
use refinery_base::SwarmRole;

fn convoy_with_evidence(evidence: Vec<EvidenceReceipt>) -> Convoy {
	Convoy {
		id: "convoy-1".into(),
		title: "Human evidence".into(),
		goal: "Surface receipts".into(),
		tasks: vec![ConvoyTask {
			id: "task-1".into(),
			title: "Task".into(),
			prompt: "do work".into(),
			role: SwarmRole::Polecat,
			depends_on: Vec::new(),
			touch_paths: Vec::new(),
			acceptance_filter: None,
			model: None,
			max_turns: None,
			status: ConvoyTaskStatus::Completed,
			attempt: 1,
			subagent_id: Some(7),
			branch: Some("loop/task-1".into()),
			commit_sha: Some("deadbeefcafe".into()),
			worktree_git_root: None,
			artifact_summary: None,
			refinery_retries: 0,
			prior_feedback: Vec::new(),
			contract: None,
			autonomy: None,
			tool_policy: None,
			evidence,
			process_groups: Vec::new(),
		}],
		created_at_secs: 0,
		history: Vec::new(),
	}
}

#[test]
fn render_shows_evidence_count_and_last_receipt_kind() {
	let report = EvidenceReceipt::new(
		EvidenceKind::WorkerReport,
		"convoy-1",
		"task-1",
		1,
		Some(7),
		Some("loop/task-1".into()),
		None,
		"worker report",
	);
	let mut landed = report.clone();
	landed.kind = EvidenceKind::Landed;
	landed.commit_sha = Some("deadbeefcafe".into());
	landed.detail = "merged".into();

	let rendered = render_convoy(&convoy_with_evidence(vec![report, landed]));
	assert!(rendered.contains(" evidence=2 last=landed"), "{rendered}");
}

#[test]
fn render_omits_evidence_when_there_are_no_receipts() {
	let rendered = render_convoy(&convoy_with_evidence(Vec::new()));
	assert!(!rendered.contains(" evidence="), "{rendered}");
}

#[test]
fn render_uses_char_safe_commit_prefix() {
	let mut convoy = convoy_with_evidence(Vec::new());
	let sha = format!("{}deadbeef", "🦀".repeat(9));
	convoy.tasks[0].commit_sha = Some(sha.clone());
	let expected: String = sha.chars().take(12).collect();
	let rendered = render_convoy(&convoy);
	assert!(
		rendered.contains(&format!("commit={expected}")),
		"{rendered}"
	);
	assert!(!rendered.contains(&format!("commit={sha}")));
	assert!(!rendered.contains('\u{fffd}'));
}

#[test]
fn compact_payload_excludes_prompts_evidence_details_and_transcripts() {
	let mut convoy = convoy_with_evidence(vec![EvidenceReceipt::new(
		EvidenceKind::WorkerReport,
		"convoy-1",
		"task-1",
		1,
		None,
		None,
		None,
		"SECRET_EVIDENCE_DETAIL_LOG",
	)]);
	convoy.tasks[0].prompt = "SECRET_FULL_PROMPT".into();
	convoy.tasks[0].artifact_summary = Some("SECRET_ARTIFACT_TRANSCRIPT\nsecond line".into());
	convoy.tasks[0].refinery_retries = 9;

	let json = serde_json::to_string(&compact_convoy_show(&convoy)).expect("compact JSON");
	assert!(json.contains("\"prompt_chars\":18"), "{json}");
	assert!(json.contains("\"evidence_count\":1"));
	assert!(json.contains("\"evidence_last_kind\":\"worker_report\""));
	assert!(!json.contains("SECRET_FULL_PROMPT"), "{json}");
	assert!(!json.contains("SECRET_EVIDENCE_DETAIL_LOG"), "{json}");
	assert!(json.contains("SECRET_ARTIFACT_TRANSCRIPT"), "{json}");
	assert!(!json.contains("second line"), "{json}");
	assert!(!json.contains("refinery_retries"), "{json}");
	let human = render_compact_convoy_show(&convoy);
	assert!(human.contains("prompt_chars=18"), "{human}");
	assert!(!human.contains("SECRET_FULL_PROMPT"), "{human}");
	assert!(!human.contains("SECRET_EVIDENCE_DETAIL_LOG"), "{human}");
	assert!(!human.contains("second line"), "{human}");
}

#[test]
fn compact_list_bounds_entries_and_reports_omissions() {
	let convoy = convoy_with_evidence(Vec::new());
	let convoys: Vec<Convoy> = (0..(COMPACT_CONVOY_LIMIT + 3))
		.map(|i| Convoy {
			id: format!("convoy-{i}"),
			..convoy.clone()
		})
		.collect();
	let compact = compact_convoy_list(&convoys, COMPACT_CONVOY_LIMIT);
	assert_eq!(compact.convoys.len(), COMPACT_CONVOY_LIMIT);
	assert_eq!(compact.omitted_convoys, 3);
	assert_eq!(compact.task_counts.completed, convoys.len());
	let human = render_compact_convoy_list(&convoys);
	assert!(human.contains("3 more convoy(s)"), "{human}");
	assert!(!human.contains("SECRET"), "{human}");
}

#[test]
fn compact_convoy_status_claim_requires_completed_tasks() {
	let mut convoy = convoy_with_evidence(Vec::new());
	convoy.tasks[0].status = ConvoyTaskStatus::ReadyForRefinery;
	assert_eq!(convoy_status_label(&convoy), "ready_for_refinery");
	convoy.tasks[0].status = ConvoyTaskStatus::Completed;
	assert_eq!(convoy_status_label(&convoy), "all_tasks_completed");
}
