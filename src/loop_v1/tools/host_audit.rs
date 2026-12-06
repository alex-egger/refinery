//! `host_audit`: this machine telling on itself, layer by layer, read-only.
//!
//! The tool reads this host for what should not be running, listening or starting on its own.
//! It changes nothing: no file is written, nothing is killed, disabled, removed or chmod-ed,
//! and it never runs `sudo`. It reads `/proc` and the filesystem itself where it can, and
//! otherwise runs a command from a fixed list, by absolute path, each with a timeout, in a
//! clean environment (`LANG=C`, nothing else inherited but the variables one
//! command names as its own, to find the session's bus). No command reaches the network.
//!
//! It never prints a secret: it does not read a process's environment (the one exception is
//! the handful of named proxy and certificate variables the `trust` layer reads, with any
//! credentials cut out), a private key, a `.env*` file, a credential store or a shell
//! history. A configuration file is shown by path, size and time, never by content — except
//! the few whose whole content is the finding: `/etc/ld.so.preload`, `/etc/hosts`,
//! `/etc/resolv.conf` and the kernel's command line. A process is its executable, its account
//! and its start time; a command line is not shown.
//!
//! Every answer ends with what it could not read and with the line that this is the machine
//! telling on itself: a compromise at the kernel level can hide from every check it makes,
//! and no run of this tool calls a machine clean. What it reads goes to the model that called
//! it, so a local model keeps it on this machine.
//!
//! On macOS and Windows every action answers one sentence naming the `shell` command that
//! does the same, and stops; the layers below are for Linux, where this machine runs.
//!
//! Submodules: [`common`] holds the fixed command list and the rendering every layer shares;
//! the rest are the layers, one action each, and [`summary`] runs the quick ones.

mod accounts;
mod boot;
mod changes;
mod common;
mod listeners;
mod logins;
mod packages;
mod persistence;
mod processes;
mod summary;
mod trust;

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use common::render;

/// The actions the tool answers, as the `parameters` names them.
const ACTIONS: &[&str] = &[
	"listeners",
	"processes",
	"persistence",
	"accounts",
	"boot",
	"logins",
	"changes",
	"trust",
	"packages",
	"summary",
];

#[derive(Debug, Clone, Default, Deserialize)]
pub struct HostAuditArgs {
	/// Which layer to read: `listeners`, `processes`, `persistence`, `accounts`, `boot`,
	/// `logins`, `changes`, `trust`, `packages`, or `summary` for the flags of the quick
	/// layers in one answer.
	pub action: String,
	/// For `changes`: files changed in the last N days, 1 to 30. Three when omitted.
	#[serde(default)]
	pub days: Option<u16>,
}

pub struct HostAudit;

impl Tool for HostAudit {
	const NAME: &'static str = "host_audit";
	type Error = ToolExecutionError;
	type Args = HostAuditArgs;
	type Output = String;

	fn description(&self) -> String {
		"Read this machine for what should not be running, listening or starting on its own: \
		 what listens and what connects out, the processes and where they run from, what starts \
		 by itself, the accounts, the kernel and boot state, the logins, the files changed \
		 lately, the trust anchors and proxy variables, and the distribution's own package \
		 check. Read-only: it changes nothing, never runs sudo, reaches no network, and never \
		 prints a secret. It is the machine telling on itself, and no run of it calls a machine \
		 clean. What it reads goes to the model that called it, so a local model keeps it on \
		 this machine."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["action"],"properties":{
			"action":{"type":"string","enum":ACTIONS,"description":"listeners, processes, persistence, accounts, boot, logins, changes, trust, packages, or summary for the quick layers' flags"},
			"days":{"type":"integer","description":"For changes: files changed in the last N days, 1 to 30 (default 3)"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		host_audit_in(&args, common::now()).await
	}
}

/// The `shell` command that reads the same layer, for the platforms this tool does not read
/// itself. One sentence, and it stops.
fn platform_sentence(action: &str) -> String {
	let named = platform_commands()
		.iter()
		.find(|(name, _)| *name == action)
		.map(|(_, command)| *command)
		.unwrap_or("the commands of the layers above, one after another");
	format!(
		"host_audit reads this host itself only on Linux; for {action} on this platform, run \
		 {named} through the `shell` tool, which asks for the user's approval first"
	)
}

/// The layers and the `shell` command that reads each, on macOS.
#[cfg(any(target_os = "macos", not(target_os = "windows")))]
fn platform_commands() -> &'static [(&'static str, &'static str)] {
	&[
		("listeners", "`lsof -nP -iTCP -sTCP:LISTEN -iUDP`"),
		("processes", "`ps axo pid,user,lstart,comm`"),
		(
			"persistence",
			"`launchctl list` and `ls ~/Library/LaunchAgents /Library/LaunchAgents \
			 /Library/LaunchDaemons`",
		),
		("accounts", "`dscl . -list /Users` and `groups`"),
		("boot", "`csrutil status` and `sw_vers`"),
		(
			"logins",
			"`last` and `log show --last 7d --predicate 'process == \"sshd\"'`",
		),
		("changes", "`find /usr /etc /opt -mtime -3`"),
		(
			"trust",
			"`security list-keychains` and `env | grep -i proxy`",
		),
		(
			"packages",
			"`pkgutil --files` per package; brew has no integrity check",
		),
		(
			"summary",
			"the commands of the layers above, one after another",
		),
	]
}

/// The layers and the `shell` command that reads each, on Windows.
#[cfg(target_os = "windows")]
fn platform_commands() -> &'static [(&'static str, &'static str)] {
	&[
		("listeners", "`netstat -anob`"),
		("processes", "`tasklist /v`"),
		(
			"persistence",
			"`schtasks /query` and `Get-CimInstance Win32_StartupCommand`",
		),
		("accounts", "`net user` and `net localgroup`"),
		("boot", "`msinfo32` and `bcdedit /enum`"),
		(
			"logins",
			"`Get-WinEvent -FilterHashtable @{LogName='Security';Id=4624}`",
		),
		(
			"changes",
			"`Get-ChildItem -Recurse C:\\Windows -ErrorAction SilentlyContinue | \
			 Where-Object LastWriteTime -gt (Get-Date).AddDays(-3)`",
		),
		(
			"trust",
			"`certutil -store root` and `netsh winhttp show proxy`",
		),
		("packages", "`Get-AppxPackage` and `sfc /verifyonly`"),
		(
			"summary",
			"the commands of the layers above, one after another",
		),
	]
}

/// The tool's answer. The action is checked first, so an unknown one is an error naming the
/// ones it does, on every platform.
pub(crate) async fn host_audit_in(
	args: &HostAuditArgs,
	now: i64,
) -> Result<String, ToolExecutionError> {
	let action = args.action.trim().to_ascii_lowercase();
	if !ACTIONS.contains(&action.as_str()) {
		return Err(ToolExecutionError::other(format!(
			"action is listeners, processes, persistence, accounts, boot, logins, changes, \
			 trust, packages or summary, not {:?}",
			args.action.trim()
		)));
	}
	// The layers read Linux's own files; anywhere else the sentence names the shell command
	// that does the same, and stops.
	if !cfg!(target_os = "linux") {
		return Ok(platform_sentence(&action));
	}
	let layer = match action.as_str() {
		"listeners" => listeners::read().await,
		"processes" => processes::read().await,
		"persistence" => persistence::read().await,
		"accounts" => accounts::read().await,
		"boot" => boot::read().await,
		"logins" => logins::read().await,
		"changes" => changes::read(args.days.unwrap_or(3)).await,
		"trust" => trust::read().await,
		"packages" => packages::read().await,
		_ => summary::read().await,
	};
	Ok(render(&layer, now))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[tokio::test]
	async fn an_unknown_action_names_the_ones_it_does() {
		let refused = host_audit_in(
			&HostAuditArgs {
				action: "clean".to_string(),
				days: None,
			},
			1_796_522_580,
		)
		.await
		.expect_err("unknown action");
		assert!(
			refused.to_string().contains(
				"action is listeners, processes, persistence, accounts, boot, logins, changes, \
				 trust, packages or summary, not \"clean\""
			),
			"{refused}"
		);
	}

	#[test]
	fn every_platform_names_a_shell_command_for_every_action() {
		for action in ACTIONS {
			let said = platform_sentence(action);
			assert!(
				said.contains("through the `shell` tool"),
				"{action}: {said}"
			);
		}
	}

	/// Live smoke, run by hand, twice at most. It reads the machine it runs on: the socket
	/// tables and the quick layers, both read-only and both written to print no secret. It
	/// prints the counts and the last lines, not the listing.
	/// `cargo test --locked --offline --lib -- --ignored host_audit --nocapture`
	#[tokio::test]
	#[ignore = "reads the machine it runs on; run by hand, listeners and summary only"]
	async fn live_host_audit() {
		let now = common::now();
		for action in ["listeners", "summary"] {
			let started = std::time::Instant::now();
			let said = host_audit_in(
				&HostAuditArgs {
					action: action.to_string(),
					days: None,
				},
				now,
			)
			.await
			.unwrap_or_else(|error| format!("(not answered) {error}"));
			let rows = said.lines().count();
			let last: Vec<&str> = said.lines().rev().take(3).collect();
			eprintln!(
				"--- {action}: {rows} lines in {:?}; last lines:\n{}",
				started.elapsed(),
				last.iter().rev().cloned().collect::<Vec<_>>().join("\n")
			);
		}
	}
}
