//! The `persistence` layer: what starts by itself, newest first, so what was added last is
//! seen first.
//!
//! The places read: systemd's enabled units and timers (the system's through the fixed
//! `systemctl` command, the user's where a session bus answers), cron in every place it lives,
//! `/etc/ld.so.preload`, each account's shell start-up files, `authorized_keys`, `sudoers.d`,
//! desktop autostart entries, and the directories out-of-tree kernel modules land in. A
//! configuration file is shown by path, size and time, never by content — except
//! `/etc/ld.so.preload`, whose whole content is the finding. Cron shows the schedule and the
//! program, not the arguments.

use std::path::Path;

use super::common::{Cmd, Layer, TABLE_ROWS, mtime};
use crate::loop_v1::tools::dates;

/// `systemctl list-unit-files --state=enabled` for the system's units. It reads the unit
/// directories itself and needs no session bus.
fn system_units_cmd() -> Cmd {
	Cmd::new(
		"systemctl (the system's enabled units)",
		"/usr/bin/systemctl",
		&[
			"list-unit-files",
			"--state=enabled",
			"--no-legend",
			"--no-pager",
		],
		15,
	)
}

/// `systemctl --user list-unit-files --state=enabled` for the session's own units. It needs a
/// session bus, so it inherits the two variables that name one and nothing else; where none
/// answers, the user's units are read from the accounts' home directories instead.
fn user_units_cmd() -> Cmd {
	Cmd::new(
		"systemctl (the user's enabled units)",
		"/usr/bin/systemctl",
		&[
			"--user",
			"list-unit-files",
			"--state=enabled",
			"--no-legend",
			"--no-pager",
		],
		15,
	)
	.inheriting(&["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"])
}

/// One enabled unit of a listing: its name and nothing else. `list-unit-files --no-legend`
/// writes `unit state preset` a line, and only a line whose state is `enabled` counts; a
/// disabled unit was listed by someone asking a different question.
pub(super) fn parse_unit_listing(text: &str) -> Vec<String> {
	text.lines()
		.map(str::trim)
		.filter(|line| !line.is_empty())
		.filter_map(|line| {
			let mut fields = line.split_whitespace();
			let unit = fields.next()?;
			fields.next().filter(|state| *state == "enabled")?;
			Some(unit.to_string())
		})
		.filter(|unit| unit.ends_with(".service") || unit.ends_with(".timer"))
		.collect()
}

/// The time a unit file carries: the newest of the places the unit may sit.
fn unit_file_time(unit: &str) -> Option<(u64, i64)> {
	for dir in [
		"/etc/systemd/system",
		"/usr/lib/systemd/system",
		"/usr/local/lib/systemd/system",
	] {
		let path = Path::new(dir).join(unit);
		if let Ok(meta) = std::fs::metadata(&path) {
			return Some((meta.len(), mtime(&meta)));
		}
	}
	None
}

/// The time the unit file of a user unit carries: the accounts' own unit directories, then the
/// system's user directories, the first place that holds it.
fn user_unit_file_time(unit: &str, homes: &[std::path::PathBuf]) -> Option<(u64, i64)> {
	let own: Vec<std::path::PathBuf> = homes
		.iter()
		.map(|home| home.join(".config/systemd/user"))
		.collect();
	let places = own.into_iter().chain(
		[
			"/etc/systemd/user",
			"/usr/lib/systemd/user",
			"/usr/local/lib/systemd/user",
		]
		.map(std::path::PathBuf::from),
	);
	for dir in places {
		let path = dir.join(unit);
		if let Ok(meta) = std::fs::metadata(&path) {
			return Some((meta.len(), mtime(&meta)));
		}
	}
	None
}

/// A row for one start-up entry: what it is, when it landed, and how big it is.
fn entry_row(what: &str, path: &Path) -> String {
	match std::fs::metadata(path) {
		Ok(meta) => format!(
			"{what} {} · {} bytes · changed {}",
			path.display(),
			meta.len(),
			dates::stamp(mtime(&meta))
		),
		Err(_) => format!("{what} {} · its time is not readable", path.display()),
	}
}

/// The lines of one start-up file that fetch a script and run it. Counted, never printed: the
/// file is shown by path, size and time.
fn fetch_and_run_count(path: &Path) -> Option<usize> {
	let text = std::fs::read_to_string(path).ok()?;
	let mut count = 0usize;
	for line in text.lines() {
		let line = line.trim();
		if line.starts_with('#') {
			continue;
		}
		let fetches = ["curl ", "wget ", "curl|", "wget|", "curl -", "wget -"];
		if fetches.iter().any(|mark| line.contains(mark))
			&& (line.contains("| sh") || line.contains("| bash") || line.contains("|zsh"))
		{
			count += 1;
		}
		if line.contains("source <(curl") || line.contains("source <(wget") {
			count += 1;
		}
	}
	Some(count)
}

/// The shell start-up files an account carries, with the count of fetch-and-run lines.
fn shell_startups(home: &Path, layer: &mut Layer) {
	for name in [
		".profile",
		".bash_profile",
		".bashrc",
		".zprofile",
		".zshenv",
		".zshrc",
	] {
		let path = home.join(name);
		if !path.is_file() {
			continue;
		}
		let fetched = fetch_and_run_count(&path).unwrap_or(0);
		let mut row = entry_row("shell start-up", &path);
		if fetched > 0 {
			row = format!("! {row} · {fetched} line(s) fetch a script and run it");
		} else {
			row.push_str(" · no line fetches a script");
		}
		layer.rows.push(row);
	}
}

/// An `authorized_keys` line as its fingerprint, its type and its comment. The fingerprint is
/// OpenSSH's: the SHA-256 of the key's blob, unpadded base64, prefixed `SHA256:`.
pub(super) fn parse_key_line(line: &str) -> Option<(String, String, String)> {
	let line = line.trim();
	if line.is_empty() || line.starts_with('#') {
		return None;
	}
	// A line may carry options before the key; the type is the first field of the key itself.
	let fields: Vec<&str> = line.split_whitespace().collect();
	let (key_type, blob, comment) = match fields.as_slice() {
		[type_, blob] => ((*type_).to_string(), *blob, String::new()),
		[type_, blob, rest @ ..] => ((*type_).to_string(), *blob, rest.join(" ")),
		_ => return None,
	};
	if !key_type.starts_with("ssh-") && key_type != "ecdsa-sha2-nistp256" {
		return None;
	}
	let decoded = crate::loop_v1::base64::decode(blob).ok()?;
	let digest = ring::digest::digest(&ring::digest::SHA256, &decoded);
	// OpenSSH writes the fingerprint unpadded.
	let fingerprint = crate::loop_v1::base64::encode(digest.as_ref())
		.trim_end_matches('=')
		.to_string();
	Some((format!("SHA256:{fingerprint}"), key_type, comment))
}

/// The `authorized_keys` of one account, each key by its fingerprint, type and comment.
fn authorized_keys(home: &Path, layer: &mut Layer) {
	for name in ["authorized_keys", "authorized_keys2"] {
		let path = home.join(".ssh").join(name);
		let Ok(text) = std::fs::read_to_string(&path) else {
			continue;
		};
		let mut rows = Vec::new();
		for line in text.lines() {
			let Some((fingerprint, kind, comment)) = parse_key_line(line) else {
				continue;
			};
			rows.push(format!(
				"authorized key {} · {kind} · {fingerprint} · comment: {comment}",
				path.display()
			));
		}
		if !rows.is_empty() {
			// The file's own time first, then each key, so what was added last is seen first.
			layer.rows.push(entry_row("keys", &path));
			layer.rows.append(&mut rows);
		}
	}
}

/// The homes of the accounts that may hold start-up files, as `/etc/passwd` has them.
fn homes() -> Vec<std::path::PathBuf> {
	let mut out = Vec::new();
	if let Ok(text) = std::fs::read_to_string("/etc/passwd") {
		for line in text.lines() {
			let fields: Vec<&str> = line.split(':').collect();
			if fields.len() >= 7 {
				let home = std::path::PathBuf::from(fields[5]);
				if home.is_dir() && !out.contains(&home) {
					out.push(home);
				}
			}
		}
	}
	out
}

/// The layer's rows, newest first where a time is carried.
pub(super) async fn read() -> Layer {
	let mut layer = Layer::new("persistence");
	let homes = homes();
	let mut units: Vec<(String, u64, i64)> = Vec::new();
	let listing = super::common::run(&system_units_cmd()).await;
	if listing.ran {
		for unit in parse_unit_listing(&listing.text) {
			let (size, time) = unit_file_time(&unit).unwrap_or((0, 0));
			units.push((unit, size, time));
		}
	} else {
		layer.gaps.push(listing.gap(&system_units_cmd()));
	}
	let user_listing = super::common::run(&user_units_cmd()).await;
	let bus_answered = user_listing.ran;
	if bus_answered {
		for unit in parse_unit_listing(&user_listing.text) {
			let (size, time) = user_unit_file_time(&unit, &homes).unwrap_or((0, 0));
			units.push((unit, size, time));
		}
	} else {
		layer.gaps.push(
			"no session bus answers for the user's systemd units; they are read from the \
			 accounts' home directories instead"
				.to_string(),
		);
	}
	// Newest first: what was added last is seen first.
	units.sort_by_key(|unit| std::cmp::Reverse(unit.2));
	let mut unit_rows: Vec<String> = units
		.iter()
		.map(|(unit, size, time)| {
			format!(
				"systemd unit {unit} · {} bytes · unit file changed {}",
				size,
				dates::stamp(*time)
			)
		})
		.collect();
	layer.rows.append(&mut unit_rows);

	// The user's units from the homes, where no session bus answered.
	if !bus_answered {
		for home in &homes {
			let user_dir = home.join(".config/systemd/user");
			if let Ok(entries) = std::fs::read_dir(&user_dir) {
				for entry in entries.filter_map(Result::ok) {
					layer
						.rows
						.push(entry_row("user systemd unit", &entry.path()));
				}
			}
		}
	}

	// Cron, in every place it lives: the schedule and the program, never the arguments.
	cron(&mut layer);

	// ld.so.preload: its whole content is the finding, so it is shown.
	match std::fs::read_to_string("/etc/ld.so.preload") {
		Ok(text) if !text.trim().is_empty() => {
			for line in text.lines().filter(|line| !line.trim().is_empty()) {
				layer
					.rows
					.push(format!("! /etc/ld.so.preload carries: {}", line.trim()));
			}
		}
		_ => layer
			.rows
			.push("/etc/ld.so.preload is absent, which is the ordinary state".to_string()),
	}

	// Each account's shell start-up files and its keys.
	for home in &homes {
		shell_startups(home, &mut layer);
		authorized_keys(home, &mut layer);
	}

	// sudoers.d and sudoers, by path and time.
	for path in [Path::new("/etc/sudoers.d"), Path::new("/etc/sudoers")] {
		if path.is_dir() {
			let mut entries: Vec<_> = std::fs::read_dir(path)
				.into_iter()
				.flatten()
				.filter_map(Result::ok)
				.map(|entry| entry.path())
				.collect();
			entries.sort();
			for entry in entries {
				layer.rows.push(entry_row("sudoers entry", &entry));
			}
		} else if path.is_file() {
			layer.rows.push(entry_row("sudoers file", path));
		}
	}

	// Desktop autostart entries, system-wide and per account.
	for dir in homes
		.iter()
		.map(|home| home.join(".config/autostart"))
		.chain(std::iter::once(std::path::PathBuf::from(
			"/etc/xdg/autostart",
		))) {
		if let Ok(entries) = std::fs::read_dir(&dir) {
			for entry in entries.filter_map(Result::ok) {
				layer
					.rows
					.push(entry_row("desktop autostart", &entry.path()));
			}
		}
	}

	// The directories out-of-tree kernel modules land in, for the running kernel.
	let running = std::fs::read_to_string("/proc/sys/kernel/osrelease")
		.map(|text| text.trim().to_string())
		.unwrap_or_default();
	for tail in ["updates", "extramodules", "weak-updates"] {
		for base in ["/usr/lib/modules", "/lib/modules"] {
			let dir = Path::new(base).join(&running).join(tail);
			if dir.is_dir() {
				let count = std::fs::read_dir(&dir)
					.into_iter()
					.flatten()
					.filter_map(Result::ok)
					.count();
				layer.rows.push(format!(
					"out-of-tree module directory {} · {count} entr(ies)",
					dir.display()
				));
			}
		}
	}

	// Newest first where a time is carried: sort every row by its `changed` stamp, flags first.
	sort_newest_first(&mut layer.rows);
	layer.capped(TABLE_ROWS);
	layer.said = format!(
		"{} place(s) a thing may start from; cron shows its schedule and its program, not its \
		 arguments",
		layer.rows.len() + layer.left_out
	);
	layer
}

/// A cron line as its schedule and its program: the five time fields, the account where the
/// file carries one, and the first word of the command. Nothing after the first word is read.
pub(super) fn parse_cron_line(line: &str) -> Option<String> {
	let line = line.trim();
	if line.is_empty() || line.starts_with('#') {
		return None;
	}
	let fields: Vec<&str> = line.split_whitespace().collect();
	if fields.len() < 6 {
		return None;
	}
	// `/etc/crontab` and `/etc/cron.d` carry a user field; a personal crontab does not.
	let has_user = fields[5].parse::<u32>().is_ok() || fields[5] == "root" || fields[5] == "*";
	let (schedule, program) = if fields.len() >= 7 && has_user {
		(&fields[..5], fields[6])
	} else {
		(&fields[..5], fields[5])
	};
	Some(format!("cron {} · program {}", schedule.join(" "), program))
}

/// Cron in every place it lives: the system tables, the drop-in directories, and the users'
/// own crontabs where they are readable.
fn cron(layer: &mut Layer) {
	for table in ["/etc/crontab"] {
		if let Ok(text) = std::fs::read_to_string(table) {
			for line in text.lines().filter(|line| !line.trim().is_empty()) {
				if let Some(parsed) = parse_cron_line(line) {
					layer.rows.push(parsed);
				}
			}
		}
	}
	if let Ok(entries) = std::fs::read_dir("/etc/cron.d") {
		let mut paths: Vec<_> = entries
			.filter_map(Result::ok)
			.map(|entry| entry.path())
			.collect();
		paths.sort();
		for path in paths {
			if let Ok(text) = std::fs::read_to_string(&path) {
				for line in text.lines() {
					if let Some(parsed) = parse_cron_line(line) {
						layer.rows.push(format!("{parsed} · in {}", path.display()));
					}
				}
			}
		}
	}
	for kind in ["hourly", "daily", "weekly", "monthly"] {
		let dir = Path::new("/etc/cron").join(kind);
		if let Ok(entries) = std::fs::read_dir(&dir) {
			for entry in entries.filter_map(Result::ok) {
				layer
					.rows
					.push(entry_row(&format!("cron {kind}"), &entry.path()));
			}
		}
	}
	if let Ok(entries) = std::fs::read_dir("/var/spool/cron/crontabs") {
		for entry in entries.filter_map(Result::ok) {
			layer
				.rows
				.push(entry_row("personal crontab", &entry.path()));
		}
	} else {
		layer.gaps.push(
			"the users' own crontabs under /var/spool/cron are not readable without root; \
			 `crontab -l` per account reads one (not run here)"
				.to_string(),
		);
	}
}

/// Rows with a `changed <stamp>` go newest first; flagged rows are kept ahead of their group.
fn sort_newest_first(rows: &mut [String]) {
	rows.sort_by_key(|row| {
		let stamp = row
			.split_once("changed ")
			.and_then(|(_, rest)| {
				crate::loop_v1::tools::dates::unix(rest.get(..20).unwrap_or(rest))
			})
			.unwrap_or(i64::MAX);
		(!row.starts_with("! "), std::cmp::Reverse(stamp))
	});
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_unit_listing_is_read_one_unit_a_line() {
		let listing = "sshd.service                          enabled enabled\n\
			pacman-cache.timer                    enabled enabled\n\
			updatedb.timer                        disabled disabled\n\
			\n\
			8 units listed.\n";
		let units = parse_unit_listing(listing);
		assert_eq!(units, ["sshd.service", "pacman-cache.timer"]);
	}

	#[test]
	fn a_cron_line_is_its_schedule_and_its_program_and_nothing_more() {
		// The system table carries a user field between the schedule and the command.
		assert_eq!(
			parse_cron_line(
				"17 *  * * *   root    cd / && run-parts --report /etc/cron.hourly"
			),
			Some("cron 17 * * * * · program cd".to_string())
		);
		// A personal crontab has no user field.
		assert_eq!(
			parse_cron_line("*/5 * * * * /home/blue/.local/bin/poll --quiet --token-file x"),
			Some("cron */5 * * * * · program /home/blue/.local/bin/poll".to_string())
		);
		// Comments and environment lines are not schedules.
		assert_eq!(parse_cron_line("# m h dom mon dow user command"), None);
		assert_eq!(parse_cron_line("SHELL=/bin/sh"), None);
	}

	const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJl3zMxJ8obXr3AlzV6Hu9D5jTBcB+kXDuY\
		 Pulb9ZUrO blue@bench";

	#[test]
	fn a_keys_line_is_read_as_its_fingerprint_its_type_and_its_comment() {
		let (fingerprint, kind, comment) = parse_key_line(KEY).expect("parsed");
		assert_eq!(kind, "ssh-ed25519");
		assert_eq!(comment, "blue@bench");
		// The fingerprint is the SHA-256 of the decoded blob, unpadded base64: the same key
		// always carries the same fingerprint, and no part of the key itself is printed.
		assert!(fingerprint.starts_with("SHA256:"));
		assert_eq!(fingerprint.len(), "SHA256:".len() + 43);
		// A comment carrying a path is a comment, and nothing is read from it.
		let (_, _, comment) = parse_key_line(
			"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJl3zMxJ8obXr3AlzV6Hu9D5jTBcB+kXDuYPulb9ZUrO \
			 deployed 2026-11-30 by hand",
		)
		.expect("parsed");
		assert_eq!(comment, "deployed 2026-11-30 by hand");
		assert!(parse_key_line("# a comment").is_none());
		assert!(parse_key_line("").is_none());
		assert!(parse_key_line("not-a-key line here").is_none());
	}
}
