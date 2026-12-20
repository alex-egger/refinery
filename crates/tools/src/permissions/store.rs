//! The grants a workspace keeps between runs: `<git-common-dir>/loop/permissions.json`, the
//! run-state directory the convoy snapshot already resolves.
//!
//! The file is a JSON array of tool names, and nothing else: never a key, never an argument,
//! never a path. `shell` is never in it, because a command is arbitrary and nothing is greenlit
//! for all time. A file that cannot be parsed is refused with the line named, and nothing from
//! it is applied — the rules carry on without it, and the refusal is named on the first prompt.

use std::{
	fs, io,
	path::{Path, PathBuf},
	sync::{LazyLock, Mutex},
};

use refinery_base::Error;

use super::{
	Group, SHELL,
	rules::{self, Rule, answer},
};
use crate::workspace::{WORKSPACE_ROOT, repo::resolve_repo_layout};

/// The grant file's name inside the run-state directory.
const GRANTS_FILE_NAME: &str = "permissions.json";

/// A notice held for the first prompt: why a refused grant file was refused, or — when the file
/// applied — which tools its kept grants cover.
static NOTICE: LazyLock<Mutex<Option<String>>> = LazyLock::new(|| Mutex::new(None));

fn notice() -> std::sync::MutexGuard<'static, Option<String>> {
	NOTICE.lock().unwrap_or_else(|error| error.into_inner())
}

/// Where this workspace keeps its grants, when it keeps any. A workspace with no git repository
/// behind it has no such directory: grants stay in memory for the run, and nothing is written.
pub fn grants_path() -> Option<PathBuf> {
	resolve_repo_layout(&WORKSPACE_ROOT)
		.ok()
		.map(|layout| layout.git_common_dir.join("loop").join(GRANTS_FILE_NAME))
}

/// Read this workspace's grant file into the rules, as startup does. A refused file is named on
/// the first prompt; the rules carry on without it either way.
pub fn load() -> Result<Vec<String>, Error> {
	match grants_path() {
		Some(path) => load_from(&path),
		None => Ok(Vec::new()),
	}
}

/// Read one grant file into the rules, refusing it by name when it does not parse. A file that
/// applies leaves the notice naming the tools it covers, so the start says what will not ask.
fn load_from(path: &Path) -> Result<Vec<String>, Error> {
	match read(path) {
		Ok(grants) => {
			rules::apply_kept(grants.clone());
			if !grants.is_empty() {
				*notice() = Some(format!(
					"the kept grants of this workspace apply: {} will not ask",
					grants.join(", ")
				));
			}
			Ok(grants)
		}
		Err(error) => {
			*notice() = Some(format!(
				"the kept grants in `{path}` were refused, and none of them is applied: {error}",
				path = path.display()
			));
			Err(error)
		}
	}
}

/// What this start wants said on the first prompt: why a grant file was refused, or — when one
/// applied — which tools its kept grants cover. Named once, and only once.
pub fn take_notice() -> Option<String> {
	notice().take()
}

/// Grant `tool` "always in this workspace": it is allowed now, and kept for the runs to come.
///
/// The run answer is set whatever happens to the file, so a write that fails still leaves this
/// run answered; only a written grant is marked kept. A workspace with nowhere to keep a file
/// grants the run alone, and `/permissions` says it will not be kept.
pub fn always(tool: &str) -> Result<(), Error> {
	match grants_path() {
		Some(path) => always_in(&path, tool),
		None => {
			answer(&Group::Tool(tool.to_string()), Rule::Allow);
			Ok(())
		}
	}
}

/// Take `tool`'s kept grant back: the file stops naming it, and the rules forget it. A tool
/// that was never kept is not an error.
pub fn take_back(tool: &str) -> Result<(), Error> {
	match grants_path() {
		Some(path) => take_back_in(&path, tool),
		None => Ok(()),
	}
}

/// Take every kept grant back, the way `/permissions reset` does.
pub fn take_back_all() -> Result<(), Error> {
	match grants_path() {
		Some(path) => take_back_all_in(&path),
		None => Ok(()),
	}
}

/// Grant `tool` against the grant file at `path`, and keep it in the rules once written.
fn always_in(path: &Path, tool: &str) -> Result<(), Error> {
	if tool == SHELL {
		return Err("the shell asks every time: no command is greenlit for all time".into());
	}
	// The run answer holds whatever happens to the file: a write that fails must not leave
	// the user answering for the same tool again this run.
	answer(&Group::Tool(tool.to_string()), Rule::Allow);
	let mut grants = rules::kept();
	if !grants.iter().any(|kept| kept == tool) {
		grants.push(tool.to_string());
	}
	write(path, &grants)?;
	rules::apply_kept(grants);
	Ok(())
}

/// Take `tool`'s kept grant back against the grant file at `path`.
fn take_back_in(path: &Path, tool: &str) -> Result<(), Error> {
	let mut grants = rules::kept();
	if !grants.iter().any(|kept| kept == tool) {
		return Ok(());
	}
	grants.retain(|kept| kept != tool);
	write(path, &grants)?;
	rules::apply_kept(grants);
	Ok(())
}

/// Take every kept grant back against the grant file at `path`.
fn take_back_all_in(path: &Path) -> Result<(), Error> {
	if rules::kept().is_empty() {
		return Ok(());
	}
	write(path, &[])?;
	rules::apply_kept(Vec::new());
	Ok(())
}

/// Read a grant file. A file that is not there is no grants; a file that cannot be parsed, or
/// that names something that is not a tool name, is refused with the line it went wrong on.
fn read(path: &Path) -> Result<Vec<String>, Error> {
	let text = match fs::read_to_string(path) {
		Ok(text) => text,
		Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
		Err(error) => return Err(format!("it could not be read: {error}").into()),
	};
	let grants: Vec<String> = serde_json::from_str(&text)
		.map_err(|error| format!("it could not be parsed: {error}"))?;
	for grant in &grants {
		let line = line_of(&text, grant);
		if grant.is_empty() || grant.trim() != grant || grant.chars().any(char::is_whitespace)
		{
			return Err(format!("`{grant}` on line {line} is not a tool name").into());
		}
		if grant == SHELL {
			return Err(format!(
				"`shell` on line {line} cannot be kept: no command is greenlit for all time"
			)
			.into());
		}
	}
	Ok(grants)
}

/// Write the grant file: the tool names, one JSON array, and nothing else. The file is created
/// so only its owner reads it, and its run-state directory so only its owner enters it — the
/// grants say what will not ask, and that is nobody's but this workspace's user.
fn write(path: &Path, grants: &[String]) -> Result<(), Error> {
	if let Some(parent) = path.parent() {
		make_private_dir(parent)?;
	}
	let mut text = serde_json::to_string_pretty(grants)?;
	text.push('\n');
	write_private(path, text.as_bytes())?;
	Ok(())
}

/// Create `parent` and any missing parent above it, so only its owner can enter it. A mode is
/// paid attention to where the directory is created; one that is already there is left as the
/// user keeps it.
///
/// Both versions are compiled on every platform and the name is the platform's own, so the one
/// this machine does not run is type-checked and linted here rather than on a runner of its own
/// after a push.
#[cfg(unix)]
fn make_private_dir_unix(parent: &Path) -> Result<(), Error> {
	use std::os::unix::fs::DirBuilderExt;
	std::fs::DirBuilder::new()
		.recursive(true)
		.mode(0o700)
		.create(parent)?;
	Ok(())
}

#[allow(dead_code)]
fn make_private_dir_other(parent: &Path) -> Result<(), Error> {
	fs::create_dir_all(parent)?;
	Ok(())
}

#[cfg(not(unix))]
use self::make_private_dir_other as make_private_dir;
#[cfg(unix)]
use self::make_private_dir_unix as make_private_dir;

/// Write `bytes` to `path`, creating it so only its owner can read it. A file that is already
/// there keeps its mode; the grant file is rewritten, not replaced.
#[cfg(unix)]
fn write_private_unix(path: &Path, bytes: &[u8]) -> Result<(), Error> {
	use std::io::Write as _;
	use std::os::unix::fs::OpenOptionsExt;
	let mut file = fs::OpenOptions::new()
		.write(true)
		.create(true)
		.truncate(true)
		.mode(0o600)
		.open(path)?;
	file.write_all(bytes)?;
	Ok(())
}

#[allow(dead_code)]
fn write_private_other(path: &Path, bytes: &[u8]) -> Result<(), Error> {
	fs::write(path, bytes)?;
	Ok(())
}

#[cfg(not(unix))]
use self::write_private_other as write_private;
#[cfg(unix)]
use self::write_private_unix as write_private;

/// The 1-based line `needle` first appears on in `text`, for a refusal that names it.
fn line_of(text: &str, needle: &str) -> usize {
	text.split_once(needle)
		.map_or(1, |(before, _)| before.matches('\n').count() + 1)
}

#[cfg(test)]
mod tests;
