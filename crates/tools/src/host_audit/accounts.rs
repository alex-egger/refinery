//! The `accounts` layer: the accounts with a login shell, every account with uid 0, and who
//! sits in the groups that are a power over this machine.
//!
//! `/etc/passwd` and `/etc/group` are world readable and are read directly; `/etc/shadow` is
//! not read at all — it is named as not readable without root, and stays so.

use super::common::Layer;

/// The groups this layer names: the two that root with, the one that reaches every container
/// without a password, and the ones that read the journal.
const GROUPS: &[&str] = &[
	"wheel",
	"sudo",
	"docker",
	"adm",
	"system-journal",
	"systemd-journal",
];

/// The shells that are not a login.
const NOT_A_SHELL: &[&str] = &["/nologin", "/false", "/sync"];

/// One account of `/etc/passwd`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Account {
	pub(super) name: String,
	pub(super) uid: u32,
	pub(super) home: String,
	pub(super) shell: String,
}

/// `/etc/passwd` in full, one account a line. Lines of another shape are left out.
pub(super) fn parse_passwd(text: &str) -> Vec<Account> {
	text.lines()
		.filter_map(|line| {
			let fields: Vec<&str> = line.split(':').collect();
			if fields.len() < 7 {
				return None;
			}
			let uid = fields[2].parse::<u32>().ok()?;
			Some(Account {
				name: fields[0].to_string(),
				uid,
				home: fields[5].to_string(),
				shell: fields[6].to_string(),
			})
		})
		.collect()
}

/// One group of `/etc/group`: its name and its member names.
pub(super) fn parse_group_line(line: &str) -> Option<(String, Vec<String>)> {
	let fields: Vec<&str> = line.trim().split(':').collect();
	if fields.len() < 4 {
		return None;
	}
	Some((
		fields[0].to_string(),
		fields[3]
			.split(',')
			.map(str::trim)
			.filter(|name| !name.is_empty())
			.map(str::to_string)
			.collect(),
	))
}

/// The layer's rows: the login accounts, the uid-0 accounts, the groups, and the sentence
/// about the shadow file.
pub(super) async fn read() -> Layer {
	let mut layer = Layer::new("accounts");
	let text = match std::fs::read_to_string("/etc/passwd") {
		Ok(text) => text,
		Err(_) => {
			layer.gaps.push("/etc/passwd was not readable".to_string());
			return layer;
		}
	};
	let accounts = parse_passwd(&text);
	let logins: Vec<&Account> = accounts
		.iter()
		.filter(|account| {
			!NOT_A_SHELL
				.iter()
				.any(|shell| account.shell.ends_with(shell))
		})
		.collect();
	let roots: Vec<&Account> = accounts.iter().filter(|account| account.uid == 0).collect();
	for account in &logins {
		layer.rows.push(format!(
			"account {} · uid {} · home {} · shell {}",
			account.name, account.uid, account.home, account.shell
		));
	}
	let mut root_rows: Vec<String> = roots
		.iter()
		.map(|account| format!("account {} · uid 0", account.name))
		.collect();
	if roots.len() == 1 {
		root_rows.insert(
			0,
			"exactly one account with uid 0, which is right".to_string(),
		);
	} else {
		root_rows.insert(
			0,
			format!(
				"! {} accounts with uid 0; one is right, two is a finding",
				roots.len()
			),
		);
	}
	layer.rows.splice(0..0, root_rows);
	if let Ok(text) = std::fs::read_to_string("/etc/group") {
		for line in text.lines() {
			let Some((name, members)) = parse_group_line(line) else {
				continue;
			};
			if !GROUPS.contains(&name.as_str()) {
				continue;
			}
			let marked = if name == "docker" && !members.is_empty() {
				"! "
			} else {
				""
			};
			let note = if name == "docker" {
				" (docker is root over this machine without a password)"
			} else {
				""
			};
			layer.rows.push(format!(
				"{marked}group {name} · {} member(s): {}{note}",
				members.len(),
				if members.is_empty() {
					"none".to_string()
				} else {
					members.join(", ")
				}
			));
		}
	} else {
		layer.gaps.push("/etc/group was not readable".to_string());
	}
	layer.rows.push(
		"/etc/shadow is not read: the password fields are not readable without root, and no \
		 run of this tool asks for them"
			.to_string(),
	);
	layer.said = format!(
		"{} account(s) with a login shell, {} with uid 0, and the groups that are a power over \
		 this machine",
		logins.len(),
		roots.len()
	);
	layer.capped(super::common::TABLE_ROWS);
	layer
}
