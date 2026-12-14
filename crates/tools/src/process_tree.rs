//! Taking a whole process tree down when a command times out.
//!
//! Unix puts the child in a process group of its own, so one signal reaches the whole tree.
//! Windows has nothing like that for a plain child: `taskkill /T` walks the tree from the
//! parent instead, and only finds it while the parent is still alive. So the guard has to be
//! dropped while its child lives: keep the child in the calling scope and borrow it, never
//! hand it away.

use std::process::{Command as StdCommand, Stdio};

use tokio::process::{Child, Command};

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
		Self { pid: child.id() }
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
		#[cfg(unix)]
		if pid > 1 {
			// Even the killer is a child the tools started, and none of them is told this
			// run's keys: [`refinery_base::keys::child_environment`] keeps the rest.
			let mut kill = StdCommand::new("kill");
			kill.env_clear();
			kill.envs(refinery_base::keys::child_environment());
			let _ = kill
				.args(["-KILL", "--", &format!("-{pid}")])
				.stdin(Stdio::null())
				.stdout(Stdio::null())
				.stderr(Stdio::null())
				.status();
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
