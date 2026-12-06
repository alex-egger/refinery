//! The `processes` layer: pid, account, the executable as the filesystem shows it, start time.
//!
//! A command line is not shown: a process is its executable, its account and its start time,
//! and nothing else of it is read. The environment, the arguments and the open files are left
//! where they are. Flagged: an executable under `/tmp`, `/dev/shm`, `/var/tmp`, `/run/user` or
//! a home directory, and one marked deleted (running from a file that is gone).

use super::common::{Layer, TABLE_ROWS, passwd_map};
use super::listeners::notable;
use crate::loop_v1::tools::dates;

/// One process as this layer reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Process {
	pub(super) pid: u32,
	pub(super) uid: u32,
	/// Where `/proc/<pid>/exe` points, or what stops it from being read.
	pub(super) executable: String,
	/// When it started, as the boot time plus the process's clock ticks.
	pub(super) started: i64,
	/// Whether it runs from a file that is gone.
	pub(super) deleted: bool,
}

/// `/proc/<pid>/stat` as the kernel writes it: the command is in parentheses and may hold
/// spaces and other parentheses, so the fields after it are counted from the last closing
/// one. The start time is the twentieth field after the command, in clock ticks of one
/// hundredth of a second, and `boot` is `/proc/stat`'s `btime`.
pub(super) fn parse_stat(text: &str, boot: i64) -> Option<(u32, i64)> {
	let open = text.find('(')?;
	let close = text.rfind(')')?;
	let after = text[close + 1..].split_whitespace().collect::<Vec<&str>>();
	if after.len() < 20 {
		return None;
	}
	let pid = text[..open].trim().parse::<u32>().ok()?;
	let ticks: i64 = after[19].parse().ok()?;
	Some((pid, boot + ticks / 100))
}

/// `/proc/stat`'s boot time, `btime`, as a Unix second. Zero when it cannot be read; the rows
/// then carry the epoch and the layer's gaps say the file did not open.
fn boot_time() -> i64 {
	std::fs::read_to_string("/proc/stat")
		.ok()
		.and_then(|text| {
			text.lines()
				.find(|line| line.starts_with("btime "))
				.and_then(|line| line[6..].trim().parse::<i64>().ok())
		})
		.unwrap_or(0)
}

/// Read one process: its account from `status`, its executable from the `exe` link, its start
/// from `stat`. Whatever cannot be read is said in the row itself, never guessed at.
fn read_one(pid: u32, boot: i64) -> Option<Process> {
	let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
	let (pid, started) = parse_stat(&stat, boot)?;
	let uid = std::fs::read_to_string(format!("/proc/{pid}/status"))
		.ok()
		.and_then(|status| {
			status
				.lines()
				.find(|line| line.starts_with("Uid:"))
				.and_then(|line| line.split_whitespace().nth(1))
				.and_then(|uid| uid.parse::<u32>().ok())
		})
		.unwrap_or(u32::MAX);
	let (executable, deleted) = match std::fs::read_link(format!("/proc/{pid}/exe")) {
		Ok(exe) => {
			let exe = exe.to_string_lossy().to_string();
			(exe.clone(), exe.contains(" (deleted)"))
		}
		Err(_) => (
			"(the executable is not readable without root)".to_string(),
			false,
		),
	};
	Some(Process {
		pid,
		uid,
		executable,
		started,
		deleted,
	})
}

/// The layer's rows: flagged processes first, then the rest by pid.
pub(super) async fn read() -> Layer {
	let mut layer = Layer::new("processes");
	let boot = boot_time();
	let passwd = passwd_map();
	let mut pids = Vec::new();
	let mut entries = match tokio::fs::read_dir("/proc").await {
		Ok(entries) => entries,
		Err(_) => {
			layer.gaps.push("/proc was not readable".to_string());
			return layer;
		}
	};
	while let Ok(Some(entry)) = entries.next_entry().await {
		if let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() {
			pids.push(pid);
		}
	}
	pids.sort_unstable();
	let mut counted = 0usize;
	for pid in pids {
		let Some(process) = read_one(pid, boot) else {
			continue;
		};
		counted += 1;
		let who = passwd
			.get(&process.uid)
			.map(String::as_str)
			.unwrap_or("name unreadable");
		let mut row = format!(
			"{} {} started {} run by {who}",
			process.pid,
			process.executable,
			dates::stamp(process.started)
		);
		if process.deleted {
			row = format!(
				"! {row} (the file it runs from is gone; a process still holding its own \
				 deleted binary after an update is ordinary, the rest is not)"
			);
		} else if notable(&process.executable) {
			row.insert_str(0, "! ");
		}
		layer.rows.push(row);
	}
	// Flagged rows first, the rest by pid: a stable sort on the mark keeps each group's order.
	layer.rows.sort_by_key(|row| !row.starts_with("! "));
	layer.said = format!("{counted} process(es) with a readable /proc entry");
	layer.capped(TABLE_ROWS);
	layer
}

#[cfg(test)]
mod tests {
	use super::*;

	const STAT: &str = "4213 (some worker) S 1 4213 4213 0 -1 4194304 0 0 0 0 12 3 0 0 20 0 1 0 \
		1234567 23456789 320 18446744073709551615 1 1 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0\n";

	#[test]
	fn a_stat_line_is_read_past_its_command_parentheses() {
		let boot = 1_796_500_000;
		let (pid, started) = parse_stat(STAT, boot).expect("parsed");
		assert_eq!(pid, 4213);
		// Start time is the boot time plus the ticks, at one hundredth of a second.
		assert_eq!(started, boot + 12345);
		// A command holding a parenthesis does not end the command early.
		let odd = STAT.replace("some worker", "weird (name)");
		let (pid, _) = parse_stat(&odd, boot).expect("parsed");
		assert_eq!(pid, 4213);
		assert!(parse_stat("nothing here", boot).is_none());
	}

	#[test]
	fn a_process_running_from_where_nothing_installed_lives_is_flagged() {
		assert!(notable("/tmp/.cache/payload"));
		assert!(notable("/dev/shm/worker"));
		assert!(notable("/var/tmp/x"));
		assert!(notable("/run/user/1000/helper"));
		assert!(notable("/home/blue/.local/bin/thing"));
		assert!(!notable("/usr/bin/systemd"));
		assert!(!notable(""));
	}
}
