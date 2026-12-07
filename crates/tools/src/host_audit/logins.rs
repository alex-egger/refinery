//! The `logins` layer: the last logins and whether they are still on, what the journal holds
//! of ssh over the last week, and the two lines of `sshd_config` that matter.
//!
//! `last` reads the wtmp file through the fixed command; the journal through `journalctl`,
//! which this account may not be allowed to read, and that is said as what it is. Nothing of
//! a password or a key is read here: an accepted login names who came from where and when.

use std::path::Path;

use super::common::{Cmd, Layer, TABLE_ROWS};

/// `last -F -n 40`, full times so the year is never guessed.
fn last_cmd() -> Cmd {
	Cmd::new(
		"last (the logins of this machine)",
		"/usr/bin/last",
		&["-F", "-n", "40"],
		10,
	)
}

/// `journalctl` over the ssh units for the last week, quiet and without a pager.
fn journal_cmd() -> Cmd {
	Cmd::new(
		"journalctl (ssh over the last week)",
		"/usr/bin/journalctl",
		&[
			"-u",
			"ssh",
			"-u",
			"sshd",
			"--since",
			"-7 days",
			"--no-pager",
			"--quiet",
		],
		20,
	)
}

/// One login of a `last -F` listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Login {
	pub(super) who: String,
	pub(super) from: String,
	/// When it began, as `last` writes the full time.
	pub(super) began: String,
	/// Whether it is still on.
	pub(super) still_on: bool,
}

/// The days of the week `last -F` writes a date with. A third field that is one of these
/// means the line has no remote host: the login was local, and the tty is the where.
const DAYS: &[&str] = &["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// `last -F` as this layer reads it: `who tty from day month date time year`, full times, and
/// the still-on marker in the line's own words. The `wtmp begins` trailer is not a login, and
/// a line of another shape is left out.
pub(super) fn parse_last(text: &str) -> Vec<Login> {
	text.lines()
		.filter(|line| !line.trim().is_empty())
		.filter_map(|line| {
			let fields: Vec<&str> = line.split_whitespace().collect();
			// `wtmp begins <time>` and the two-field tail lines are not logins.
			if fields.len() < 7 || (fields[0] == "wtmp" && fields[1] == "begins") {
				return None;
			}
			let still_on = line.contains("still logged in");
			let (from, date_at) = if DAYS.contains(&fields[2]) {
				(fields[1].to_string(), 2usize)
			} else {
				(fields[2].to_string(), 3usize)
			};
			Some(Login {
				who: fields[0].to_string(),
				from,
				began: fields[date_at..date_at + 5].join(" "),
				still_on,
			})
		})
		.collect()
}

/// The ssh lines of a journal slice, counted by what they say: accepted, failed, and the rest.
pub(super) fn parse_journal(text: &str) -> (usize, usize, Vec<String>) {
	let mut accepted = Vec::new();
	let mut failed = 0usize;
	for line in text.lines() {
		if line.contains("Accepted") {
			accepted.push(line.trim().to_string());
		} else if line.contains("Failed") || line.contains("Invalid user") {
			failed += 1;
		}
	}
	(accepted.len(), failed, accepted)
}

/// The two lines of `sshd_config` that matter, where the file exists. A commented-out setting
/// is named as the default it leaves in force.
pub(super) fn sshd_config_lines(text: &str) -> Vec<String> {
	let mut out = Vec::new();
	for wanted in ["PermitRootLogin", "PasswordAuthentication"] {
		let set = text
			.lines()
			.map(str::trim)
			.filter(|line| !line.starts_with('#'))
			.find(|line| line.starts_with(wanted))
			.map(str::to_string);
		out.push(match set {
			Some(line) => format!("sshd_config: {line}"),
			None => format!(
				"sshd_config: {wanted} is not set, so the built-in default stands (comment it \
				 in, or set it, to make it say so)"
			),
		});
	}
	out
}

/// The layer's rows: the last logins, the ssh week, and the sshd lines.
pub(super) async fn read() -> Layer {
	let mut layer = Layer::new("logins");
	let last = super::common::run(&last_cmd()).await;
	if last.ran {
		let logins = parse_last(&last.text);
		for login in &logins {
			layer.rows.push(format!(
				"login {} from {} began {}{}",
				login.who,
				login.from,
				login.began,
				if login.still_on { " · still on" } else { "" }
			));
		}
		layer.said = format!("{} login(s) in wtmp, newest first", logins.len());
	} else {
		layer.gaps.push(last.gap(&last_cmd()));
		layer.said = "the last logins".to_string();
	}
	let journal = super::common::run(&journal_cmd()).await;
	if journal.ran {
		let (accepted, failed, shown) = parse_journal(&journal.text);
		layer.rows.push(format!(
			"ssh over the last week: {accepted} accepted, {failed} failed or invalid"
		));
		for line in shown.iter().rev().take(8) {
			layer.rows.push(format!("  {line}"));
		}
	} else {
		layer.gaps.push(format!(
			"{}; add this account to the systemd-journal group, or run `{}` by hand",
			journal.gap(&journal_cmd()),
			journal_cmd().as_typed()
		));
	}
	let config = Path::new("/etc/ssh/sshd_config");
	if config.is_file() {
		match std::fs::read_to_string(config) {
			Ok(text) => layer.rows.append(&mut sshd_config_lines(&text)),
			Err(_) => layer
				.gaps
				.push("/etc/ssh/sshd_config exists but is not readable".to_string()),
		}
	} else {
		layer
			.rows
			.push("no /etc/ssh/sshd_config: no ssh server is configured here".to_string());
	}
	layer.capped(TABLE_ROWS);
	layer
}

#[cfg(test)]
mod tests {
	use super::*;

	const LAST: &str = "blue    pts/2        192.168.1.44     Tue Dec  1 10:00:11 2026   still logged in\n\
		root     tty1                              Mon Nov 30 09:14:02 2026 - down (end of run)\n\
		blue    pts/1        10.0.0.8         Sun Nov 29 21:03:44 2026 - Sun Nov 29 23:59:01 2026  (02:55)\n\
		\nwtmp begins Mon Nov  2 06:00:33 2026\n";

	#[test]
	fn a_last_listing_is_who_from_when_and_whether_still_on() {
		let logins = parse_last(LAST);
		assert_eq!(logins.len(), 3, "the wtmp trailer is not a login");
		assert_eq!(logins[0].who, "blue");
		assert_eq!(logins[0].from, "192.168.1.44");
		assert!(logins[0].still_on);
		assert_eq!(logins[0].began, "Tue Dec 1 10:00:11 2026");
		assert!(!logins[1].still_on);
		// A local login names the terminal, not a remote address that is not there.
		assert_eq!(logins[1].from, "tty1");
		assert_eq!(logins[2].from, "10.0.0.8");
	}

	#[test]
	fn a_journal_week_is_counted_and_the_acceptances_are_shown() {
		let journal = "Dec 01 10:00:11 host sshd[912]: Accepted publickey for blue from \
			192.168.1.44 port 55012 ssh2: ED25519 SHA256:abcdefgh\n\
			Dec 01 10:05:02 host sshd[990]: Failed password for invalid user admin from \
			203.0.113.9 port 55013 ssh2\n\
			Dec 01 10:05:11 host sshd[990]: Invalid user admin from 203.0.113.9 port 55013\n";
		let (accepted, failed, shown) = parse_journal(journal);
		assert_eq!(accepted, 1);
		assert_eq!(failed, 2);
		assert_eq!(shown.len(), 1);
		assert!(shown[0].contains("Accepted publickey for blue"));
	}

	#[test]
	fn the_two_sshd_lines_that_matter_are_named_and_defaults_are_said_so() {
		let set = "Port 22\n#PermitRootLogin prohibit-password\nPasswordAuthentication no\n";
		assert_eq!(
			sshd_config_lines(set),
			[
				"sshd_config: PermitRootLogin is not set, so the built-in default stands \
				 (comment it in, or set it, to make it say so)",
				"sshd_config: PasswordAuthentication no",
			]
		);
		let both = "# comment\nPermitRootLogin no\nPasswordAuthentication yes\n";
		assert_eq!(
			sshd_config_lines(both),
			[
				"sshd_config: PermitRootLogin no",
				"sshd_config: PasswordAuthentication yes",
			]
		);
	}
}
