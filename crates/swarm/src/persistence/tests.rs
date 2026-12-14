use std::{
	fs,
	path::{Path, PathBuf},
	sync::Mutex,
	thread,
};

use super::recovery::requeue_running_tasks;
use super::{
	ConvoyStore, SNAPSHOT_VERSION, initialize, initialize_or_degrade, reset_for_tests,
	schema::{SNAPSHOT_FILE_NAME, SnapshotFile, write_snapshot_atomic},
};
// Only the Unix harness takes the repo lock, so the names it needs are imported there.
#[cfg(unix)]
use super::lock::{LOCK_FILE_NAME, acquire_repo_lock};
use crate::{
	convoy::{
		ConvoyAssignment, ConvoyTaskSpec, ConvoyTaskStatus, EscalationInput, TaskFeedbackKind,
		claim_ready_wave, collect_refinery_candidates, convoy_paused, create_convoy,
		current_convoy_task, get_convoy, list_convoys, list_escalations, record_escalation,
		set_convoy_paused, update_convoy_task,
	},
	worktree::{resolve_repo_layout, tests::init_temp_git_repo},
};

static TEST_SERIAL: Mutex<()> = Mutex::new(());

/// A test that degraded the session clears it on the way out, panicking or not, so tests run
/// side by side do not see each other's degraded state.
struct DegradeGuard;

impl Drop for DegradeGuard {
	fn drop(&mut self) {
		refinery_tools::workspace::repo::clear_degraded_for_tests();
	}
}

struct TestRepo {
	_dir: PathBuf,
	common_dir: PathBuf,
}

impl TestRepo {
	fn new() -> Self {
		let (dir, _) = init_temp_git_repo(None);
		let layout = resolve_repo_layout(&dir).expect("temp repo layout");
		Self {
			_dir: dir,
			common_dir: layout.git_common_dir,
		}
	}

	fn snapshot_path(&self) -> PathBuf {
		self.common_dir.join("loop").join(SNAPSHOT_FILE_NAME)
	}

	#[cfg(unix)]
	fn lock_path(&self) -> PathBuf {
		self.common_dir.join("loop").join(LOCK_FILE_NAME)
	}
}

fn spec(id: &str) -> ConvoyTaskSpec {
	ConvoyTaskSpec {
		id: id.to_string(),
		title: id.to_string(),
		prompt: format!("do {id}"),
		touch_paths: vec![format!("src/{id}.rs")],
		..Default::default()
	}
}

#[test]
fn roundtrip_preserves_state_and_advances_counters() {
	let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
	reset_for_tests();
	let repo = TestRepo::new();
	let first = initialize(&repo.common_dir).expect("initial init");
	assert!(first.fresh);
	assert!(first.durable);
	let convoy = create_convoy("First", "goal", vec![spec("one")]).expect("create");
	assert_eq!(convoy.id, "convoy-1");
	let escalation = record_escalation(EscalationInput {
		subagent_id: None,
		convoy_id: Some(convoy.id.clone()),
		convoy_task_id: Some("one".to_string()),
		branch: None,
		summary: "blocked".to_string(),
		details: "details".to_string(),
		options: vec![],
	});
	assert_eq!(escalation.id, 1);

	reset_for_tests();
	let report = initialize(&repo.common_dir).expect("restart");
	assert!(!report.fresh);
	assert_eq!(report.convoys, 1);
	assert_eq!(report.escalations, 1);
	assert_eq!(list_convoys()[0].id, "convoy-1");
	assert_eq!(list_escalations(false)[0].id, 1);
	assert_eq!(
		create_convoy("Second", "goal", vec![spec("two")])
			.expect("create after restart")
			.id,
		"convoy-2"
	);
	assert_eq!(
		record_escalation(EscalationInput {
			subagent_id: None,
			convoy_id: None,
			convoy_task_id: None,
			branch: None,
			summary: "b".into(),
			details: "d".into(),
			options: vec![],
		})
		.id,
		2
	);
	let saved = fs::read(repo.snapshot_path()).expect("snapshot bytes");
	let parsed: SnapshotFile = serde_json::from_slice(&saved).expect("valid snapshot JSON");
	assert_eq!(parsed.version, SNAPSHOT_VERSION);
	assert_eq!(parsed.next_convoy_num, 3);
	assert_eq!(parsed.next_escalation_id, 3);
	reset_for_tests();
}

#[test]
fn running_tasks_are_requeued_with_fenced_generation_and_history() {
	let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
	reset_for_tests();
	let repo = TestRepo::new();
	initialize(&repo.common_dir).expect("init");
	let convoy = create_convoy("Worker", "goal", vec![spec("worker")]).expect("create");
	let wave = claim_ready_wave(&convoy.id).expect("claim");
	assert_eq!(wave[0].1.attempt, 1);
	update_convoy_task(&convoy.id, "worker", |task| {
		task.subagent_id = Some(7);
		task.branch = Some("loop/task-old".to_string());
		task.commit_sha = Some("deadbeef".to_string());
		task.worktree_git_root = Some(PathBuf::from("/tmp/old-worktree"));
		task.artifact_summary = Some("partial result".to_string());
		task.refinery_retries = 2;
	});
	let assignment = ConvoyAssignment {
		convoy_id: convoy.id.clone(),
		task_id: "worker".to_string(),
		attempt: 1,
	};

	reset_for_tests();
	let report = initialize(&repo.common_dir).expect("restart");
	assert_eq!(report.requeued_running, 1);
	let restored = get_convoy(&convoy.id).expect("restored convoy");
	let task = restored.tasks.first().expect("task").clone();
	let history = &restored.history;
	assert_eq!(task.status, ConvoyTaskStatus::Pending);
	assert_eq!(task.attempt, 2);
	assert!(task.subagent_id.is_none());
	assert!(task.branch.is_none());
	assert!(task.commit_sha.is_none());
	assert!(task.worktree_git_root.is_none());
	assert!(task.artifact_summary.is_none());
	let recovery = task
		.prior_feedback
		.last()
		.expect("restart recovery feedback");
	assert_eq!(recovery.kind, TaskFeedbackKind::RestartRecovery);
	assert_eq!(recovery.attempt, 1);
	assert!(recovery.detail.contains("Restart recovery"), "{recovery:?}");
	assert_eq!(
		task.prompt, "do worker",
		"recovery feedback must not be appended to the clipped prompt"
	);
	assert_eq!(
		task.refinery_retries, 2,
		"a restart must not refund the Refinery retry budget"
	);
	assert_eq!(history.len(), 1);
	assert_eq!(history[0].attempt, 1);
	assert_eq!(history[0].branch.as_deref(), Some("loop/task-old"));
	assert_eq!(history[0].commit_sha.as_deref(), Some("deadbeef"));
	assert_eq!(
		history[0].worktree_git_root.as_deref(),
		Some(Path::new("/tmp/old-worktree"))
	);

	assert_eq!(
		current_convoy_task(&assignment.convoy_id, &assignment.task_id, 1, Some(7))
			.unwrap_err()
			.to_string(),
		"stale attempt 1 (current attempt 2)"
	);
	assert_eq!(
		claim_ready_wave(&convoy.id).expect("re-claim")[0].1.attempt,
		3
	);
	reset_for_tests();
}

#[test]
fn ready_for_refinery_and_other_states_survive_restart_unchanged() {
	let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
	reset_for_tests();
	let repo = TestRepo::new();
	initialize(&repo.common_dir).expect("init");
	let convoy = create_convoy(
		"Mixed",
		"goal",
		vec![spec("ready"), spec("failed"), spec("pending")],
	)
	.expect("create");
	let wave = claim_ready_wave(&convoy.id).expect("claim");
	assert_eq!(wave.len(), 3);
	update_convoy_task(&convoy.id, "ready", |task| {
		task.status = ConvoyTaskStatus::ReadyForRefinery;
		task.branch = Some("loop/task-ready".to_string());
		task.commit_sha = Some("cafebabe".to_string());
		task.worktree_git_root = Some(PathBuf::from("/tmp/ready-wt"));
	});
	update_convoy_task(&convoy.id, "failed", |task| {
		task.status = ConvoyTaskStatus::Failed;
	});
	update_convoy_task(&convoy.id, "pending", |task| {
		task.status = ConvoyTaskStatus::Pending;
	});

	reset_for_tests();
	let report = initialize(&repo.common_dir).expect("restart");
	assert_eq!(report.requeued_running, 0);
	assert_eq!(report.ready_for_refinery, 1);
	assert_eq!(report.failed, 1);
	assert_eq!(report.pending, 1);
	let restored = get_convoy(&convoy.id).expect("convoy");
	let ready = restored.tasks.iter().find(|t| t.id == "ready").unwrap();
	assert_eq!(ready.status, ConvoyTaskStatus::ReadyForRefinery);
	assert_eq!(ready.branch.as_deref(), Some("loop/task-ready"));
	assert_eq!(ready.commit_sha.as_deref(), Some("cafebabe"));
	assert_eq!(
		ready.worktree_git_root.as_deref(),
		Some(Path::new("/tmp/ready-wt"))
	);
	assert!(restored.history.is_empty());
	assert_eq!(
		restored
			.tasks
			.iter()
			.find(|t| t.id == "failed")
			.unwrap()
			.status,
		ConvoyTaskStatus::Failed
	);
	assert_eq!(
		restored
			.tasks
			.iter()
			.find(|t| t.id == "pending")
			.unwrap()
			.status,
		ConvoyTaskStatus::Pending
	);
	assert_eq!(collect_refinery_candidates(Some(&convoy.id)).len(), 1);
	reset_for_tests();
}

#[test]
fn pause_flag_survives_restart_and_resume_clears_it() {
	let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
	reset_for_tests();
	let repo = TestRepo::new();
	initialize(&repo.common_dir).expect("init");
	let convoy = create_convoy("Paused", "goal", vec![spec("held")]).expect("create");
	assert!(
		!convoy_paused(&convoy.id),
		"an untouched Convoy runs by default"
	);

	set_convoy_paused(&convoy.id, true).expect("pause");

	reset_for_tests();
	initialize(&repo.common_dir).expect("restart");
	assert!(
		convoy_paused(&convoy.id),
		"a harness restart must not silently resume a paused Convoy"
	);

	set_convoy_paused(&convoy.id, false).expect("resume");
	assert!(!convoy_paused(&convoy.id));
	reset_for_tests();
}

#[test]
fn malformed_and_unsupported_snapshots_fail_without_overwrite() {
	let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
	reset_for_tests();
	let repo = TestRepo::new();
	initialize(&repo.common_dir).expect("init");
	let path = repo.snapshot_path();

	let corrupt = b"{ not valid json".to_vec();
	fs::write(&path, &corrupt).expect("corrupt snapshot");
	reset_for_tests();
	let error = initialize(&repo.common_dir).expect_err("malformed snapshot rejected");
	assert!(error.to_string().contains("malformed"), "{error}");
	assert_eq!(fs::read(&path).expect("bytes"), corrupt);

	let wrong_version = br#"{"version":99,"convoys":[],"escalations":[]}"#.to_vec();
	fs::write(&path, &wrong_version).expect("wrong version");
	reset_for_tests();
	let error = initialize(&repo.common_dir).expect_err("version rejected");
	assert!(error.to_string().contains("version"), "{error}");
	assert_eq!(fs::read(&path).expect("bytes"), wrong_version);
	reset_for_tests();
}

#[test]
fn snapshot_writes_are_complete_and_temps_are_cleaned_up() {
	let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
	reset_for_tests();
	let repo = TestRepo::new();
	initialize(&repo.common_dir).expect("init");
	let path = repo.snapshot_path();
	let parent = path.parent().unwrap();

	thread::scope(|scope| {
		for i in 0..8 {
			let snapshot = SnapshotFile {
				version: SNAPSHOT_VERSION,
				convoys: vec![
					create_convoy("Threaded", "goal", vec![spec(&format!("t{i}"))])
						.expect("create"),
				],
				escalations: Vec::new(),
				next_convoy_num: i + 1,
				next_escalation_id: 1,
				paused_convoys: Vec::new(),
			};
			let path = &path;
			scope.spawn(move || write_snapshot_atomic(path, &snapshot).expect("atomic write"));
		}
	});
	let bytes = fs::read(&path).expect("final snapshot");
	serde_json::from_slice::<SnapshotFile>(&bytes).expect("complete JSON, no torn write");
	assert!(
		!fs::read_dir(parent)
			.expect("read dir")
			.filter_map(Result::ok)
			.any(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
	);

	let target_dir = parent.join("not-a-file");
	fs::create_dir_all(&target_dir).expect("target dir");
	assert!(
		write_snapshot_atomic(&target_dir, &SnapshotFile::from(&ConvoyStore::default()))
			.is_err()
	);
	assert!(
		!fs::read_dir(parent)
			.expect("read dir")
			.filter_map(Result::ok)
			.any(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
	);
	reset_for_tests();
}

#[cfg(unix)]
#[test]
fn repo_lock_excludes_a_second_harness() {
	let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
	reset_for_tests();
	let repo = TestRepo::new();
	initialize(&repo.common_dir).expect("init holds lock");
	let lock_path = repo.lock_path();
	let result = thread::spawn(move || acquire_repo_lock(&lock_path).map(|_| ()))
		.join()
		.expect("lock thread");
	let error = result.expect_err("second lock rejected");
	assert!(error.to_string().contains("another refinery"), "{error}");
	reset_for_tests();
}

/// An interactive session has somebody to tell: with the repo lock held by this test, the boot
/// degrades the session instead of refusing it, and the reason names the lock file. Nothing
/// was written to the snapshot, and the tools the gate withholds are withheld.
#[cfg(unix)]
#[test]
fn a_held_lock_degrades_the_session_instead_of_refusing_it() {
	let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
	let _degraded = DegradeGuard;
	reset_for_tests();
	let repo = TestRepo::new();
	let lock_path = repo.lock_path();
	let _lock = acquire_repo_lock(&lock_path).expect("the test holds the lock");

	let report = initialize_or_degrade(&repo.common_dir);

	let reason = report.degraded.clone().expect("the session is degraded");
	assert!(
		reason.contains("another refinery harness process"),
		"{reason}"
	);
	assert!(
		reason.contains(lock_path.display().to_string().as_str()),
		"{reason}"
	);
	assert!(!report.fresh, "nothing was created for the session");
	assert_eq!(report.convoys, 0);
	assert!(
		!repo.snapshot_path().exists(),
		"a degraded session writes no snapshot"
	);
	// The notice says what is off, and repeats the reason with the file in it.
	assert!(
		report
			.tui_lines()
			.iter()
			.any(|line| line.contains("off for this session")),
		"{:?}",
		report.tui_lines()
	);
	assert!(
		report.tui_lines().iter().any(|line| line.contains(&reason)),
		"{:?}",
		report.tui_lines()
	);
	// The tools that need the convoy state are withheld through the same gate as outside a
	// repository.
	assert!(refinery_tools::workspace::repo::session_degraded().is_some());
	assert!(!refinery_tools::workspace::repo::git_backed_features_available());
	reset_for_tests();
}

/// A snapshot that cannot be read degrades the session instead of refusing it, and the reason
/// names the file and the error. The bytes stay as they were, and the strict entry point —
/// what an unattended run refuses through — still refuses the very same state.
#[test]
fn a_corrupt_snapshot_degrades_the_session_instead_of_refusing_it() {
	let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
	let _degraded = DegradeGuard;
	reset_for_tests();
	let repo = TestRepo::new();
	initialize(&repo.common_dir).expect("init");
	let path = repo.snapshot_path();
	let corrupt = b"{ not valid json".to_vec();
	fs::write(&path, &corrupt).expect("corrupt snapshot");
	reset_for_tests();

	let report = initialize_or_degrade(&repo.common_dir);

	let reason = report.degraded.clone().expect("the session is degraded");
	assert!(reason.contains("malformed convoy snapshot"), "{reason}");
	assert!(
		reason.contains(path.display().to_string().as_str()),
		"{reason}"
	);
	assert_eq!(
		fs::read(&path).expect("bytes"),
		corrupt,
		"nothing overwrote it"
	);
	assert!(
		!refinery_tools::workspace::repo::git_backed_features_available(),
		"the degraded session is offered no convoy tool"
	);

	// The same state refuses the strict entry point unchanged: an unattended run has nobody
	// to tell, so nothing can be degraded there.
	reset_for_tests();
	let error = initialize(&repo.common_dir).expect_err("the strict boot refuses");
	assert!(
		error.to_string().contains("malformed convoy snapshot"),
		"{error}"
	);
	assert_eq!(fs::read(&path).expect("bytes"), corrupt);
	reset_for_tests();
}

#[test]
fn snapshot_preserves_contract_autonomy_and_evidence_through_recovery() {
	let value = serde_json::json!({
		"version": SNAPSHOT_VERSION,
		"convoys": [{
			"id": "convoy-legacy",
			"title": "Legacy",
			"goal": "preserve additive state",
			"created_at_secs": 1,
			"tasks": [{
				"id": "one",
				"title": "One",
				"prompt": "do work",
				"role": "polecat",
				"depends_on": [],
				"touch_paths": [],
				"acceptance_filter": null,
				"model": null,
				"max_turns": null,
				"status": "running",
				"subagent_id": 7,
				"branch": "loop/task-old",
				"commit_sha": "deadbeef",
				"worktree_git_root": null,
				"artifact_summary": null,
				"refinery_retries": 0,
				"contract": { "objective": "Land it", "acceptance": ["cargo check green"] },
				"autonomy": { "max_depth": 2, "may_delegate": false, "max_turns": 9 },
				"evidence": [{
					"kind": "worker_report",
					"convoy_id": "convoy-legacy",
					"task_id": "one",
					"attempt": 1,
					"subagent_id": 7,
					"branch": "loop/task-old",
					"commit_sha": "deadbeef",
					"detail": "seen before restart",
					"recorded_at_secs": 11
				}]
			}]
		}],
		"escalations": [],
		"next_convoy_num": 2,
		"next_escalation_id": 1
	});
	let snapshot: SnapshotFile =
		serde_json::from_value(value).expect("snapshot with additive fields");
	assert_eq!(snapshot.version, SNAPSHOT_VERSION);
	let mut store = ConvoyStore::from(snapshot);
	let original = &store.convoys[0].tasks[0];
	assert_eq!(
		original.contract.as_ref().expect("contract").objective,
		"Land it"
	);
	let envelope = original.autonomy.expect("autonomy");
	assert_eq!(
		(
			envelope.max_depth,
			envelope.may_delegate,
			envelope.max_turns
		),
		(2, false, Some(9))
	);
	let evidence_before = original.evidence.clone();
	assert_eq!(evidence_before.len(), 1);

	assert_eq!(requeue_running_tasks(&mut store), 1);
	let recovered = &store.convoys[0].tasks[0];
	assert_eq!(recovered.status, ConvoyTaskStatus::Pending);
	assert_eq!(recovered.attempt, 1);
	assert_eq!(
		recovered.contract.as_ref().expect("contract").objective,
		"Land it"
	);
	assert_eq!(recovered.autonomy.expect("autonomy").max_depth, 2);
	assert_eq!(recovered.evidence, evidence_before);
}

/// The snapshot holds every convoy and escalation of this machine, in plain text, so it is
/// private from its first byte and not only after the write.
#[cfg(unix)]
#[test]
fn the_snapshot_is_readable_by_its_owner_alone() {
	let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
	reset_for_tests();
	let repo = TestRepo::new();
	initialize(&repo.common_dir).expect("initial init");
	use std::os::unix::fs::PermissionsExt;
	let mode = std::fs::metadata(repo.snapshot_path())
		.expect("the snapshot is written")
		.permissions()
		.mode()
		& 0o777;
	assert_eq!(mode, 0o600, "the snapshot is the user's alone");
	reset_for_tests();
}
