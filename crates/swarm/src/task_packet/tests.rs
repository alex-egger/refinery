use std::path::PathBuf;

use super::*;
use crate::contract::TaskContract;
use crate::convoy::{ConvoyTaskStatus, TaskFeedbackKind};

fn convoy_with(dependency_summary: Option<String>, dependencies: Vec<String>) -> Convoy {
	Convoy {
		id: "convoy-packet".to_string(),
		title: "Packet Convoy".to_string(),
		goal: "Compile bounded task packets".to_string(),
		tasks: vec![
			ConvoyTask {
				id: "upstream".to_string(),
				title: "Upstream".to_string(),
				prompt: "probe".to_string(),
				role: SwarmRole::Polecat,
				depends_on: vec![],
				touch_paths: vec!["src/upstream.rs".to_string()],
				acceptance_filter: None,
				model: None,
				max_turns: None,
				status: ConvoyTaskStatus::Completed,
				attempt: 1,
				subagent_id: Some(1),
				branch: Some("loop/task-1".to_string()),
				commit_sha: Some("deadbeefcafebabe".to_string()),
				worktree_git_root: Some(PathBuf::from("/tmp/wt")),
				artifact_summary: dependency_summary,
				refinery_retries: 0,
				prior_feedback: Vec::new(),
				contract: None,
				autonomy: None,
				tool_policy: None,
				evidence: Vec::new(),
				process_groups: Vec::new(),
			},
			ConvoyTask {
				id: "downstream".to_string(),
				title: "Downstream".to_string(),
				prompt: "Implement the bounded compiler.".to_string(),
				role: SwarmRole::ConvoyLead,
				depends_on: dependencies,
				touch_paths: vec!["src/swarm.rs".to_string(), "src/swarm.rs".to_string()],
				acceptance_filter: Some("worker_result".to_string()),
				model: None,
				max_turns: None,
				status: ConvoyTaskStatus::Running,
				attempt: 1,
				subagent_id: Some(2),
				branch: None,
				commit_sha: None,
				worktree_git_root: None,
				artifact_summary: None,
				refinery_retries: 0,
				prior_feedback: Vec::new(),
				contract: None,
				autonomy: None,
				tool_policy: None,
				evidence: Vec::new(),
				process_groups: Vec::new(),
			},
		],
		created_at_secs: 0,
		history: vec![],
	}
}

#[test]
fn normalize_clips_dedupes_and_sorts_entries() {
	let entries = vec![
		ContextEntry {
			kind: ContextKind::Dependency,
			label: "z-dep".to_string(),
			detail: "z".repeat(800),
		},
		ContextEntry {
			kind: ContextKind::TouchPath,
			label: "src/b.rs".to_string(),
			detail: "src/b.rs".to_string(),
		},
		ContextEntry {
			kind: ContextKind::TouchPath,
			label: "src/b.rs".to_string(),
			detail: "src/b.rs".to_string(),
		},
		ContextEntry {
			kind: ContextKind::TouchPath,
			label: "src/a.rs".to_string(),
			detail: "src/a.rs".to_string(),
		},
		ContextEntry {
			kind: ContextKind::Dependency,
			label: "a-dep".to_string(),
			detail: "a".to_string(),
		},
	];
	let manifest = ContextManifest::normalized(entries);
	assert_eq!(manifest.entries.len(), 4);
	assert_eq!(manifest.entries[0].label, "src/a.rs");
	assert_eq!(manifest.entries[1].label, "src/b.rs");
	assert_eq!(manifest.entries[2].label, "a-dep");
	assert_eq!(manifest.entries[3].label, "z-dep");
	assert!(manifest.entries[3].detail.chars().count() <= CONTEXT_DETAIL_MAX_CHARS);

	let many = (0..30)
		.map(|i| ContextEntry {
			kind: ContextKind::Dependency,
			label: format!("dep-{i:02}"),
			detail: "detail".to_string(),
		})
		.collect();
	assert_eq!(
		ContextManifest::normalized(many).entries.len(),
		CONTEXT_MAX_ENTRIES
	);
}

#[test]
fn rendering_is_deterministic_and_preserves_headers() {
	let convoy = convoy_with(
		Some("found the symbol".to_string()),
		vec!["upstream".to_string()],
	);
	let task = convoy.tasks[1].clone();
	let first = compile_task_packet_prompt(&convoy, &task);
	let second = compile_task_packet_prompt(&convoy, &task);
	assert_eq!(first, second);
	assert!(first.contains("### Convoy `convoy-packet` — Packet Convoy"));
	assert!(first.contains("Goal: Compile bounded task packets"));
	assert!(first.contains("Task `downstream`: Downstream"));
	assert!(first.contains("Scoped `touch_paths`: `src/swarm.rs`"));
	assert!(first.contains("Acceptance test filter: `worker_result`"));
	assert!(first.contains("#### Upstream Dependency Context"));
	assert!(first.contains("- **`upstream`**"));
	assert!(first.contains("found the symbol"));
	assert!(first.contains("#### Task Instructions"));
	assert!(first.contains("#### Lead Contract"));
	assert!(first.contains("Implement the bounded compiler."));
	assert_eq!(first.matches(WORKER_RESULT_MARKER).count(), 1);
	assert!(first.contains("#### Worker Result Contract"));
}

#[test]
fn total_prompt_is_capped_and_huge_upstream_artifact_is_bounded() {
	let convoy = convoy_with(
		Some("artifact ".repeat(4000)),
		(0..30).map(|i| format!("dep-{i}")).collect(),
	);
	let mut task = convoy.tasks[1].clone();
	task.prompt = "Keep these instructions.".to_string();
	task.touch_paths = (0..40).map(|i| format!("src/path-{i}.rs")).collect();
	task.depends_on = std::iter::once("upstream".to_string())
		.chain((0..30).map(|i| format!("zzz-dep-{i}")))
		.collect();
	let prompt = compile_task_packet_prompt(&convoy, &task);
	assert!(prompt.chars().count() <= PROMPT_MAX_CHARS);
	assert!(prompt.contains("Keep these instructions."));
	assert!(prompt.contains("#### Worker Result Contract"));
	assert_eq!(prompt.matches(WORKER_RESULT_MARKER).count(), 1);
	assert!(prompt.contains("artifact"));
}

#[test]
fn rejection_feedback_survives_instruction_clipping() {
	let convoy = convoy_with(None, vec![]);
	let mut task = convoy.tasks[1].clone();
	// Far longer than FIELD_MAX_CHARS: the old prompt-append path clipped the note away,
	// so the next worker never saw the diagnostics it was supposed to fix.
	task.prompt = "x".repeat(FIELD_MAX_CHARS * 2);
	task.record_feedback(
		TaskFeedbackKind::RefineryRejection,
		4,
		"Refinery rejection #1 of attempt 4.\nDiagnostics:\ncargo test failed in crates/tools"
			.to_string(),
	);

	let packet = TaskPacket::from_convoy(&convoy, &task);
	assert_eq!(packet.instructions.chars().count(), FIELD_MAX_CHARS);
	assert_eq!(packet.prior_feedback.len(), 1);

	let prompt = compile_task_packet_prompt(&convoy, &task);
	assert!(prompt.contains("#### Prior Feedback"), "{prompt}");
	assert!(
		prompt.contains("cargo test failed in crates/tools"),
		"feedback must survive instruction clipping: {prompt}"
	);
	assert!(prompt.chars().count() <= PROMPT_MAX_CHARS);
}

#[test]
fn only_the_newest_feedback_entries_reach_the_packet() {
	let convoy = convoy_with(None, vec![]);
	let mut task = convoy.tasks[1].clone();
	for attempt in 1..=5u64 {
		task.record_feedback(
			TaskFeedbackKind::RefineryRejection,
			attempt,
			format!("rejection-{attempt}"),
		);
	}
	assert_eq!(
		task.prior_feedback
			.iter()
			.map(|entry| entry.attempt)
			.collect::<Vec<_>>(),
		vec![2, 3, 4, 5],
		"stored feedback keeps only the newest bounded window"
	);

	let packet = TaskPacket::from_convoy(&convoy, &task);
	assert_eq!(
		packet.prior_feedback,
		vec!["rejection-3", "rejection-4", "rejection-5"]
	);
	let prompt = compile_task_packet_prompt(&convoy, &task);
	assert!(!prompt.contains("rejection-2"), "{prompt}");
	assert!(prompt.contains("rejection-5"), "{prompt}");
}

#[test]
fn packet_fields_are_bounded_and_serde_round_trips() {
	let convoy = convoy_with(None, vec![]);
	let packet = TaskPacket::from_convoy(&convoy, &convoy.tasks[1]);
	let mut oversized = packet.clone();
	oversized.instructions = "x".repeat(2000);
	oversized.goal = "🦀".repeat(900);
	let normalized = oversized.normalized();
	assert!(normalized.instructions.chars().count() <= FIELD_MAX_CHARS);
	assert!(normalized.goal.chars().count() <= FIELD_MAX_CHARS);
	let json = serde_json::to_string(&normalized).expect("serializable packet");
	let restored: TaskPacket = serde_json::from_str(&json).expect("deserializable packet");
	assert_eq!(restored, normalized);
}
#[test]
fn explicit_contract_is_bounded_and_rendered_without_breaking_result_contract() {
	let convoy = convoy_with(Some("artifact ".repeat(4000)), vec!["upstream".to_string()]);
	let mut task = convoy.tasks[1].clone();
	task.prompt = "Keep these instructions.".to_string();
	task.acceptance_filter = Some("focus_test".to_string());
	task.contract = Some(TaskContract {
		objective: "🦀".repeat(700),
		acceptance: (0..12)
			.map(|i| format!("Criterion {i}: {}", "x".repeat(300)))
			.collect(),
		manual_landing: false,
	});

	let packet = TaskPacket::from_convoy(&convoy, &task);
	assert_eq!(packet.objective.chars().count(), FIELD_MAX_CHARS);
	assert_eq!(packet.acceptance_criteria.len(), MAX_ACCEPTANCE_CRITERIA);
	assert!(
		packet
			.acceptance_criteria
			.iter()
			.all(|criterion| criterion.chars().count() <= ACCEPTANCE_CRITERION_MAX_CHARS)
	);

	let prompt = compile_task_packet_prompt(&convoy, &task);
	assert!(prompt.chars().count() <= PROMPT_MAX_CHARS);
	assert!(prompt.contains("#### Task Contract"));
	assert!(prompt.contains("Objective: 🦀"));
	assert!(prompt.contains("Criterion 0:"));
	assert!(prompt.contains("Acceptance test filter: `focus_test`"));
	assert!(prompt.contains("Goal: Compile bounded task packets"));
	assert!(prompt.contains("Keep these instructions."));
	assert!(prompt.contains("#### Lead Contract"));
	assert!(prompt.contains("#### Worker Result Contract"));
	assert_eq!(prompt.matches(WORKER_RESULT_MARKER).count(), 1);
}

#[test]
fn legacy_packet_falls_back_to_title_and_does_not_duplicate_the_filter() {
	let convoy = convoy_with(None, vec![]);
	let task = convoy.tasks[1].clone();
	assert_eq!(task.contract, None);
	let packet = TaskPacket::from_convoy(&convoy, &task);
	assert_eq!(packet.objective, "Downstream");
	assert_eq!(
		packet.acceptance_criteria,
		vec!["Pass `cargo_test(filter: \"worker_result\")`.".to_string()]
	);

	let prompt = compile_task_packet_prompt(&convoy, &task);
	assert!(prompt.contains("Acceptance test filter: `worker_result`"));
	assert!(!prompt.contains("Pass `cargo_test(filter:"));
	assert!(prompt.contains("#### Task Contract"));
	assert!(prompt.contains("Objective: Downstream"));

	let mut value = serde_json::to_value(&packet).expect("serializable packet");
	let object = value.as_object_mut().expect("packet object");
	object.remove("objective");
	object.remove("acceptance_criteria");
	let restored: TaskPacket = serde_json::from_value(value).expect("legacy packet");
	assert_eq!(restored.objective, String::new());
	assert!(restored.acceptance_criteria.is_empty());
}

#[test]
fn unicode_commit_sha_is_char_safe_in_packet_context_and_render() {
	let mut convoy = convoy_with(Some("done".to_string()), vec!["upstream".to_string()]);
	let sha = format!("{}deadbeef", "🦀".repeat(9));
	convoy.tasks[0].commit_sha = Some(sha.clone());
	let expected: String = sha.chars().take(10).collect();

	let prompt = compile_task_packet_prompt(&convoy, &convoy.tasks[1]);
	assert!(
		prompt.contains(&format!("commit `{expected}`")),
		"prompt must keep a char-safe sha prefix: {prompt}"
	);
	assert!(!prompt.contains(&format!("commit `{sha}`")));
	assert!(!prompt.contains('\u{fffd}'));

	let manifest = ContextManifest::from_convoy(&convoy, &convoy.tasks[1]);
	let rendered = TaskPacket::from_convoy(&convoy, &convoy.tasks[1]).render(&manifest);
	assert!(rendered.contains(&format!("commit `{expected}`")));
}
