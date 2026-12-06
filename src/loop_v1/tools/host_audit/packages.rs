//! The `packages` layer: the distribution's own integrity check, quoted with its conditions.
//!
//! On Arch this is `pacman -Qkk`, the files checked against the package databases, and the
//! foreign packages of `pacman -Qm`; on Debian `debsums -c` where it is installed; where `rpm`
//! is, `rpm -Va`. A check that runs past its timeout says so and names the command to run by
//! hand. `arch-audit` reads the installed packages against the known vulnerabilities, where it
//! is on the machine. Nothing is repaired, nothing is removed, and nothing reaches a mirror:
//! the checks read what is installed and stop.

use super::common::{Cmd, Layer, TABLE_ROWS};

/// `pacman -Qkk`: every installed file against the package database. A full check is slow on
/// a big install, so it carries the longest timeout in the fixed list.
fn pacman_check_cmd() -> Cmd {
	Cmd::new(
		"pacman -Qkk (the files against the databases)",
		"/usr/bin/pacman",
		&["-Qkk"],
		120,
	)
}

/// `pacman -Qm`: the packages no repository claims, which are the ones an update will not
/// touch.
fn pacman_foreign_cmd() -> Cmd {
	Cmd::new(
		"pacman -Qm (the foreign packages)",
		"/usr/bin/pacman",
		&["-Qm"],
		10,
	)
}

/// `arch-audit`: the installed packages against the published vulnerabilities.
fn arch_audit_cmd() -> Cmd {
	Cmd::new(
		"arch-audit (the known vulnerabilities)",
		"/usr/bin/arch-audit",
		&[],
		20,
	)
}

/// `debsums -c`: the files of the installed packages against their md5s, where it is
/// installed.
fn debsums_cmd() -> Cmd {
	Cmd::new(
		"debsums -c (the files against the packages' md5s)",
		"/usr/bin/debsums",
		&["-c"],
		120,
	)
}

/// `rpm -Va`: the files of the installed packages verified against their headers.
fn rpm_cmd() -> Cmd {
	Cmd::new(
		"rpm -Va (the files against their headers)",
		"/usr/bin/rpm",
		&["-Va"],
		120,
	)
}

/// A `pacman -Qkk` answer, as this layer reads it: one row a mismatch, with the package and
/// the file and the kind of mismatch in the words the command used.
pub(super) fn parse_pacman_check(text: &str) -> Vec<String> {
	let mut rows = Vec::new();
	for line in text.lines() {
		let line = line.trim();
		// `warning: linux: /boot/vmlinuz-linux (Modification time mismatch)` and, where a
		// file is missing or altered, `linux: 12 total files, 1 altered file`.
		if let Some(rest) = line.strip_prefix("warning:") {
			rows.push(rest.trim().to_string());
		} else if line.contains("altered file") || line.contains("missing file") {
			rows.push(line.to_string());
		}
	}
	rows
}

/// A `pacman -Qm` answer: the foreign packages, name and version.
pub(super) fn parse_foreign(text: &str) -> Vec<String> {
	text.lines()
		.map(str::trim)
		.filter(|line| !line.is_empty() && line.contains(' '))
		.map(str::to_string)
		.collect()
}

/// An `arch-audit` answer: the packages against known vulnerabilities, one a line.
pub(super) fn parse_arch_audit(text: &str) -> Vec<String> {
	text.lines()
		.map(str::trim)
		.filter(|line| line.contains("is affected"))
		.map(str::to_string)
		.collect()
}

/// A `debsums -c` answer: the damaged files it names.
pub(super) fn parse_debsums(text: &str) -> Vec<String> {
	text.lines()
		.map(str::trim)
		.filter(|line| line.contains("FAILED") || line.contains("damaged"))
		.map(str::to_string)
		.collect()
}

/// An `rpm -Va` answer: the changed files, as the nine flags and the path `rpm` writes them.
pub(super) fn parse_rpm(text: &str) -> Vec<String> {
	text.lines()
		.map(str::trim)
		.filter(|line| !line.is_empty() && line.len() > 11)
		.map(str::to_string)
		.collect()
}

/// What a check that finished produced. A finished run with a nonzero status is still an
/// answer — `pacman -Qkk`, `debsums -c` and `rpm -Va` all exit nonzero when they have
/// findings — so only a missing command or a timeout is no data.
async fn produced(cmd: &Cmd) -> Option<String> {
	let answer = super::common::run(cmd).await;
	if answer.missing || answer.timed_out {
		None
	} else {
		Some(answer.text)
	}
}

/// The layer's rows: whichever check this distribution answers, quoted with its conditions.
pub(super) async fn read() -> Layer {
	let mut layer = Layer::new("packages");
	let mut any = false;
	if let Some(text) = produced(&pacman_check_cmd()).await {
		any = true;
		let mismatches = parse_pacman_check(&text);
		layer.rows.push(format!(
			"pacman -Qkk ran ({}, its own conditions: the files checked as they are installed \
			 now, against the package databases) with {} mismatch(es)",
			pacman_check_cmd().as_typed(),
			mismatches.len()
		));
		for row in mismatches.iter().take(TABLE_ROWS) {
			layer.rows.push(format!("  {row}"));
		}
	}
	if !any {
		if let Some(text) = produced(&debsums_cmd()).await {
			any = true;
			let damaged = parse_debsums(&text);
			layer.rows.push(format!(
				"debsums -c ran ({}) with {} damaged file(s)",
				debsums_cmd().as_typed(),
				damaged.len()
			));
			for row in damaged.iter().take(TABLE_ROWS) {
				layer.rows.push(format!("  {row}"));
			}
		}
		if let Some(text) = produced(&rpm_cmd()).await {
			any = true;
			let changed = parse_rpm(&text);
			layer.rows.push(format!(
				"rpm -Va ran ({}) naming {} file(s) that differ",
				rpm_cmd().as_typed(),
				changed.len()
			));
			for row in changed.iter().take(TABLE_ROWS) {
				layer.rows.push(format!("  {row}"));
			}
		}
	}
	if let Some(text) = produced(&pacman_foreign_cmd()).await {
		any = true;
		let packages = parse_foreign(&text);
		layer.rows.push(format!(
			"pacman -Qm names {} foreign package(s), which no repository updates",
			packages.len()
		));
		for row in packages.iter().take(12) {
			layer.rows.push(format!("  {row}"));
		}
	}
	if let Some(text) = produced(&arch_audit_cmd()).await {
		any = true;
		let affected = parse_arch_audit(&text);
		layer.rows.push(format!(
			"arch-audit names {} installed package(s) against known vulnerabilities",
			affected.len()
		));
		for row in affected.iter().take(TABLE_ROWS) {
			layer.rows.push(format!("  {row}"));
		}
	}
	if !any {
		layer.gaps.push(
			"no integrity check of this distribution is installed here: on Arch `pacman \
			 -Qkk` and `pacman -Qm`, on Debian `debsums -c`, where rpm is `rpm -Va`"
				.to_string(),
		);
	}
	layer.said =
		"the distribution's own integrity check, quoted with its conditions".to_string();
	layer.capped(TABLE_ROWS);
	layer
}
