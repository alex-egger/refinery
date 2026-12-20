//! Taking a whole process tree down when a command times out.
//!
//! Unix puts the child in a process group of its own, so one signal reaches the whole tree.
//! Windows has nothing like that for a plain child: `taskkill /T` walks the tree from the
//! parent instead, and only finds it while the parent is still alive. So the guard has to be
//! dropped while its child lives: keep the child in the calling scope and borrow it, never
//! hand it away.
//!
//! A guard covers a clean cancellation, not the death of the harness itself: a kill the
//! harness cannot answer leaves the group running, and nothing in the next session knows it
//! exists. So a group a task's tool started is recorded — what [`SpawnGroup`] keeps — with the
//! task in the harness's durable convoy state, and the next start ends the groups whose
//! session is gone ([`end_recorded_group`]). A group is only ever ended when what /proc says
//! now matches the record: the same boot, the same leader start, and a session that is no
//! longer alive. Everything else is left alone. macOS has no `/proc`, so nothing is recorded
//! there and nothing is ended; a timeout still ends the tree it started.

use std::process::{Command as StdCommand, Stdio};
#[cfg(unix)]
use std::sync::{LazyLock, Mutex};

use tokio::process::{Child, Command};

#[cfg(unix)]
use crate::workspace::current_task_context;

/// Put `command` in a process group of its own, so a timeout touches nothing else in the session.
pub fn isolate(command: &mut Command) {
	#[cfg(unix)]
	command.process_group(0);
	// Windows has no process group to put it in: the tree is walked from the child instead.
	#[cfg(not(unix))]
	let _ = command;
}

/// Kills the tree of the process it was made for when dropped, unless disarmed first.
pub struct ProcessTree {
	pid: Option<u32>,
}

impl ProcessTree {
	pub fn new(child: &Child) -> Self {
		let pid = child.id();
		#[cfg(unix)]
		if let Some(pid) = pid {
			record_group(pid);
		}
		Self { pid }
	}

	/// The process ended on its own: leave the tree alone.
	pub(crate) fn disarm(&mut self) {
		self.pid = None;
	}
}

impl Drop for ProcessTree {
	fn drop(&mut self) {
		let Some(pid) = self.pid else {
			return;
		};
		// Even the killer is a child the tools started, and none of them is told this
		// run's keys: [`refinery_base::keys::child_environment`] keeps the rest.
		#[cfg(unix)]
		if pid > 1 {
			kill_process_group(pid);
		}
		#[cfg(windows)]
		{
			let mut kill = StdCommand::new("taskkill");
			kill.env_clear();
			kill.envs(refinery_base::keys::child_environment());
			let _ = kill
				.args(["/PID", &pid.to_string(), "/T", "/F"])
				.stdin(Stdio::null())
				.stdout(Stdio::null())
				.stderr(Stdio::null())
				.status();
		}
	}
}

#[cfg(unix)]
/// End a process group with one signal, the way the guard does.
fn kill_process_group(pgid: u32) {
	let mut kill = StdCommand::new("kill");
	kill.env_clear();
	kill.envs(refinery_base::keys::child_environment());
	let _ = kill
		.args(["-KILL", "--", &format!("-{pgid}")])
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.status();
}

/// What one child in its own process group looks like to a restart: the group's id, what
/// /proc said about when its leader and its session started, and the boot the ids belong to.
/// The session is the harness process that started the child.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnGroup {
	/// The child's process group, whose id is the leader's pid.
	pub pgid: u32,
	/// What /proc said the leader's start time was, in clock ticks since the boot.
	pub leader_start_ticks: u64,
	/// The boot the ids belong to. An id from an earlier boot is never acted on.
	pub boot_id: String,
	/// The harness process that started the child, and when it started, so another
	/// terminal's live session is never touched.
	pub session_pid: u32,
	pub session_start_ticks: u64,
}

/// What the restart decided to do with one recorded group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordedGroup {
	/// The session is gone and the group is the one recorded: it was ended.
	Ended,
	/// The session that started it is still alive — another terminal's workers: left alone.
	SessionAlive,
	/// The id does not name the recorded leader any more (nothing, or a different process):
	/// left alone.
	IdReused,
	/// The record is from before the last boot: never acted on.
	EarlierBoot,
}

/// End a recorded group if it may still be ended, and say what was done. The record must
/// match what /proc says now on three counts before any signal is sent: the boot, the
/// leader's start time, and a session that is no longer alive.
pub fn end_recorded_group(group: &SpawnGroup) -> RecordedGroup {
	#[cfg(unix)]
	{
		if group.boot_id != boot_id() {
			return RecordedGroup::EarlierBoot;
		}
		if start_ticks_of(group.session_pid) == Some(group.session_start_ticks) {
			return RecordedGroup::SessionAlive;
		}
		match start_ticks_of(group.pgid) {
			Some(ticks) if ticks == group.leader_start_ticks => {
				kill_process_group(group.pgid);
				RecordedGroup::Ended
			}
			_ => RecordedGroup::IdReused,
		}
	}
	#[cfg(not(unix))]
	{
		let _ = group;
		RecordedGroup::IdReused
	}
}

/// The boot this run belongs to. Empty when /proc cannot be asked, in which case nothing is
/// recorded and nothing is ended.
#[cfg(unix)]
static BOOT_ID: LazyLock<String> = LazyLock::new(|| {
	std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
		.map(|text| text.trim().to_string())
		.unwrap_or_default()
});

/// The boot this run belongs to, as a record's `boot_id` must match it.
#[cfg(unix)]
pub fn boot_id() -> &'static str {
	&BOOT_ID
}

/// This process, as a record's session sees it: its pid and what /proc says about when it
/// started.
#[cfg(unix)]
static SESSION: LazyLock<Option<(u32, u64)>> = LazyLock::new(|| {
	let pid = std::process::id();
	start_ticks_of(pid).map(|ticks| (pid, ticks))
});

/// What /proc says about `pid`: fields 5 (process group) and 22 (start time, in clock ticks
/// since the boot) of its stat entry. The command name in field 2 may hold spaces and
/// brackets, so the fields are read from after the last one.
#[cfg(unix)]
fn stat_fields(pid: u32) -> Option<(u32, u64)> {
	let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
	let after_comm = text.rsplit_once(')')?.1;
	let fields: Vec<&str> = after_comm.split_whitespace().collect();
	// Fields after the command name start at field 3, so field k sits at index k - 3.
	let pgrp = fields.get(5 - 3)?.parse::<u32>().ok()?;
	let start = fields.get(22 - 3)?.parse::<u64>().ok()?;
	Some((pgrp, start))
}

/// What /proc says about when `pid` started, in clock ticks since the boot. `None` when it
/// is gone or cannot be read.
#[cfg(unix)]
pub fn start_ticks_of(pid: u32) -> Option<u64> {
	stat_fields(pid).map(|(_, start)| start)
}

/// The group facts of a child just spawned in a process group of its own: its pid is the
/// group leader's. `None` when it is not its own leader (so no signal of ours may ever
/// reach it through the group), when it is already gone, or when /proc cannot be asked.
#[cfg(unix)]
pub fn group_facts_of(child_pid: u32) -> Option<SpawnGroup> {
	let (pgrp, leader_start_ticks) = stat_fields(child_pid)?;
	if pgrp != child_pid {
		return None;
	}
	let session = (*SESSION)?;
	Some(SpawnGroup {
		pgid: child_pid,
		leader_start_ticks,
		boot_id: BOOT_ID.clone(),
		session_pid: session.0,
		session_start_ticks: session.1,
	})
}

/// Who is told about a group a task's tool started, so the restart can end it: the convoy,
/// the task in it, the attempt the worker runs, and the group. The swarm installs one where
/// the convoy state is durable; without one nothing is recorded.
#[cfg(unix)]
pub type GroupRecorder = fn(&str, &str, u64, &SpawnGroup);

#[cfg(unix)]
static GROUP_RECORDER: Mutex<Option<GroupRecorder>> = Mutex::new(None);

/// Install the recorder the durable convoy state answers through. One is kept for the life
/// of the process; another call does not replace it.
#[cfg(unix)]
pub fn install_group_recorder(recorder: GroupRecorder) {
	let mut slot = GROUP_RECORDER.lock().unwrap_or_else(|e| e.into_inner());
	if slot.is_none() {
		*slot = Some(recorder);
	}
}

#[cfg(any(test, feature = "test-support"))]
#[cfg(unix)]
/// A test that installed nothing itself clears the slot, so tests run side by side do not
/// see each other's recorder.
pub fn clear_group_recorder_for_tests() {
	*GROUP_RECORDER.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Tell the recorder about a group, when one is installed and the spawn is a task's to
/// record: the task context names the convoy and the task in it.
#[cfg(unix)]
fn record_group(child_pid: u32) {
	let slot = GROUP_RECORDER.lock().unwrap_or_else(|e| e.into_inner());
	let Some(recorder) = slot.as_ref() else {
		return;
	};
	let Some(group) = group_facts_of(child_pid) else {
		return;
	};
	let Some(context) = current_task_context() else {
		return;
	};
	let Some(convoy_id) = context.convoy_id else {
		return;
	};
	let Some(task_id) = context.convoy_task_id else {
		return;
	};
	let Some(attempt) = context.convoy_attempt else {
		return;
	};
	recorder(&convoy_id, &task_id, attempt, &group);
}

/// Windows records no group and ends none: a plain child has no process group of its own, and
/// the tree is walked from the parent while it lives. A recorder is accepted and kept by
/// nothing, and no boot or start time is ever asked for.
#[cfg(not(unix))]
pub type GroupRecorder = fn(&str, &str, u64, &SpawnGroup);

#[cfg(not(unix))]
pub fn install_group_recorder(_recorder: GroupRecorder) {}

#[cfg(not(unix))]
pub fn boot_id() -> &'static str {
	""
}

#[cfg(not(unix))]
pub fn start_ticks_of(_pid: u32) -> Option<u64> {
	None
}

#[cfg(not(unix))]
pub fn group_facts_of(_child_pid: u32) -> Option<SpawnGroup> {
	None
}

#[cfg(any(test, feature = "test-support"))]
#[cfg(not(unix))]
pub fn clear_group_recorder_for_tests() {}

// The tests read /proc and signal a process group, so they run where /proc exists: Linux.
#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests;
