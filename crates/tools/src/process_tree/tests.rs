//! The hazards a recorded group must survive: a reused id, a live session, an earlier boot.

use std::path::Path;
use std::sync::Mutex as StdMutex;

use super::*;

/// Serialize the tests that touch the process-group recorder, one static per process.
static SERIAL: StdMutex<()> = StdMutex::new(());

/// Puts the recorder slot back, even when an assert above panicked.
struct RecorderGuard;

impl RecorderGuard {
	fn install(recorder: GroupRecorder) -> Self {
		install_group_recorder(recorder);
		Self
	}
}

impl Drop for RecorderGuard {
	fn drop(&mut self) {
		clear_group_recorder_for_tests();
	}
}

/// A child of its own, in a process group of its own, held so it outlives the guard.
struct Sleeper {
	child: Child,
}

impl Sleeper {
	fn spawn() -> Self {
		let mut command = Command::new("sleep");
		command
			.arg("120")
			.stdin(Stdio::null())
			.stdout(Stdio::null())
			.stderr(Stdio::null())
			.kill_on_drop(true)
			.process_group(0);
		let child = command
			.spawn()
			.unwrap_or_else(|e| panic!("sleep spawns: {e}"));
		Self { child }
	}

	/// Whether /proc still names it.
	fn alive(&self) -> bool {
		self.child
			.id()
			.is_some_and(|pid| Path::new(&format!("/proc/{pid}")).exists())
	}

	/// The facts a record keeps of it, taken while it lives.
	fn facts(&self) -> SpawnGroup {
		self.child
			.id()
			.and_then(group_facts_of)
			.unwrap_or_else(|| panic!("a child of its own group has facts"))
	}

	/// Whether it ended on its own or was signalled.
	async fn gone(&mut self) -> bool {
		matches!(self.child.try_wait(), Ok(Some(_)))
	}
}

/// A session that is genuinely gone: a process the test started and ended, with the start
/// time /proc reported while it lived.
fn gone_session() -> (u32, u64) {
	let mut gone = StdCommand::new("true")
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.spawn()
		.unwrap_or_else(|e| panic!("true spawns: {e}"));
	let pid = gone.id();
	let start =
		start_ticks_of(pid).unwrap_or_else(|| panic!("a live process has a start time"));
	gone.wait().unwrap_or_else(|e| panic!("true ends: {e}"));
	(pid, start)
}

/// Waits until the group kill has reached the child.
async fn expect_ended(sleeper: &mut Sleeper) {
	for _ in 0..50 {
		if sleeper.gone().await {
			return;
		}
		tokio::time::sleep(std::time::Duration::from_millis(20)).await;
	}
	panic!("the recorded group was not ended");
}

#[cfg(unix)]
#[tokio::test]
async fn a_recorded_group_is_ended_when_its_session_is_gone() {
	let mut sleeper = Sleeper::spawn();
	let mut group = sleeper.facts();
	let (dead_pid, dead_start) = gone_session();
	group.session_pid = dead_pid;
	group.session_start_ticks = dead_start;
	assert!(sleeper.alive());

	assert_eq!(end_recorded_group(&group), RecordedGroup::Ended);
	expect_ended(&mut sleeper).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_mismatched_leader_start_is_left_alone() {
	let sleeper = Sleeper::spawn();
	let mut group = sleeper.facts();
	// The session is genuinely gone, so the answer turns on the leader alone: its recorded
	// start does not match what /proc says, as it would for a reused id.
	let (dead_pid, dead_start) = gone_session();
	group.session_pid = dead_pid;
	group.session_start_ticks = dead_start;
	group.leader_start_ticks = group.leader_start_ticks.saturating_add(1);

	assert_eq!(end_recorded_group(&group), RecordedGroup::IdReused);
	assert!(sleeper.alive(), "a reused id is never signalled");
}

#[cfg(unix)]
#[tokio::test]
async fn a_live_session_is_left_alone() {
	let sleeper = Sleeper::spawn();
	let mut group = sleeper.facts();
	// The session that "started" it is this very test process, which is alive.
	group.session_pid = std::process::id();
	group.session_start_ticks = start_ticks_of(std::process::id())
		.unwrap_or_else(|| panic!("this process has a start"));

	assert_eq!(end_recorded_group(&group), RecordedGroup::SessionAlive);
	assert!(
		sleeper.alive(),
		"another terminal's workers are not touched"
	);
}

#[cfg(unix)]
#[tokio::test]
async fn an_id_from_an_earlier_boot_is_left_alone() {
	let sleeper = Sleeper::spawn();
	let mut group = sleeper.facts();
	group.boot_id = "00000000-0000-0000-0000-000000000000".to_string();

	assert_eq!(end_recorded_group(&group), RecordedGroup::EarlierBoot);
	assert!(
		sleeper.alive(),
		"an id from before the boot is never signalled"
	);
}

/// What the recorder saw, for the tests that drive it.
#[cfg(unix)]
static RECORDED: StdMutex<Vec<(String, String, u64, SpawnGroup)>> = StdMutex::new(Vec::new());

#[cfg(unix)]
fn capture_recorder(convoy_id: &str, task_id: &str, attempt: u64, group: &SpawnGroup) {
	RECORDED.lock().unwrap_or_else(|e| e.into_inner()).push((
		convoy_id.to_string(),
		task_id.to_string(),
		attempt,
		group.clone(),
	));
}

#[cfg(unix)]
fn recorded() -> Vec<(String, String, u64, SpawnGroup)> {
	std::mem::take(&mut *RECORDED.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(unix)]
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_task_s_spawn_is_recorded_with_its_task() {
	let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
	let _recorder = RecorderGuard::install(capture_recorder);

	let context = crate::workspace::SwarmTaskContext {
		convoy_id: Some("convoy-1".to_string()),
		convoy_task_id: Some("probe".to_string()),
		convoy_attempt: Some(2),
		..crate::workspace::SwarmTaskContext::new_root(1, 4)
	};
	let (child_pid, facts) = crate::workspace::with_task_workspace(context, async {
		let sleeper = Sleeper::spawn();
		let facts = sleeper.facts();
		let pid = sleeper.child.id().unwrap_or(0);
		// The guard the tool makes is what records, and the record names the task.
		let _tree = ProcessTree::new(&sleeper.child);
		(pid, facts)
	})
	.await;

	let recorded = recorded();
	assert_eq!(
		recorded.as_slice(),
		&[(
			"convoy-1".to_string(),
			"probe".to_string(),
			2,
			facts.clone()
		)],
		"the spawn was recorded with its task"
	);
	assert_eq!(recorded[0].3.pgid, child_pid);
}

#[cfg(unix)]
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_spawn_without_a_task_records_nothing() {
	let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
	let _recorder = RecorderGuard::install(capture_recorder);

	// No task context at all: the root session's own commands are nobody's task to record.
	let mut sleeper = Sleeper::spawn();
	let tree = ProcessTree::new(&sleeper.child);
	assert!(
		recorded().is_empty(),
		"a spawn outside a task is not recorded"
	);
	drop(tree);
	let _ = sleeper.child.wait().await;

	// And a child that is not a group leader of its own is never recorded: ending its group
	// would reach the session's own group.
	let mut command = Command::new("sleep");
	command
		.arg("120")
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.kill_on_drop(true);
	let mut child = command
		.spawn()
		.unwrap_or_else(|e| panic!("sleep spawns: {e}"));
	let tree = ProcessTree::new(&child);
	assert!(
		recorded().is_empty(),
		"a child that did not lead a group is not recorded"
	);
	drop(tree);
	// The group signal names a group the child never led, so the child is ended its own way.
	child
		.start_kill()
		.unwrap_or_else(|e| panic!("the child is ended: {e}"));
	let _ = child.wait().await;
}
