//! What every layer of [`host_audit`](super) shares: the fixed command list and how it is run,
//! the caps on a table, the redaction of a proxy's address, and the sentences every answer
//! ends with.
//!
//! Nothing here writes: no file is created or changed, no process is signalled beyond the
//! timeout of a command this module started itself, nothing is disabled, and nothing reaches
//! the network. Every command runs from an absolute path, in a clean environment (`LANG=C`,
//! nothing else inherited but the variables a command names as its own), never through `sudo`.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

/// How much of one command's output is read. A parser only wants the flagged lines, and a
/// system-wide integrity check can print more than that.
const OUTPUT_CAP: usize = 400_000;

/// One command of the fixed list. A layer runs nothing else: the program is an absolute path
/// checked on disk first, and `wait` is how long it may run before it is left behind.
pub(crate) struct Cmd {
	/// What the answer calls it.
	pub(crate) name: &'static str,
	pub(crate) path: &'static str,
	pub(crate) args: &'static [&'static str],
	pub(crate) wait: Duration,
	/// The variables this one command inherits when they are set, each named here. Nothing else
	/// of the caller's environment reaches a command, and a value is never shown.
	pub(crate) inherit: &'static [&'static str],
}

impl Cmd {
	pub(crate) const fn new(
		name: &'static str,
		path: &'static str,
		args: &'static [&'static str],
		secs: u64,
	) -> Self {
		Self {
			name,
			path,
			args,
			wait: Duration::from_secs(secs),
			inherit: &[],
		}
	}

	/// The same command, inheriting the named variables.
	pub(crate) const fn inheriting(mut self, names: &'static [&'static str]) -> Self {
		self.inherit = names;
		self
	}

	/// The command as a person would type it, for the sentence that names what to run by hand.
	pub(crate) fn as_typed(&self) -> String {
		format!("{} {}", self.path, self.args.join(" "))
	}
}

/// What one command of the fixed list came back with.
pub(crate) struct Answer {
	/// It was found on disk and finished inside its timeout.
	pub(crate) ran: bool,
	/// It is not installed.
	pub(crate) missing: bool,
	/// It ran past its timeout and was abandoned.
	pub(crate) timed_out: bool,
	pub(crate) text: String,
}

impl Answer {
	fn quiet() -> Self {
		Self {
			ran: false,
			missing: false,
			timed_out: false,
			text: String::new(),
		}
	}

	/// Not installed, for the layer to name in its unreadable list.
	pub(crate) fn absent() -> Self {
		Self {
			missing: true,
			..Self::quiet()
		}
	}

	/// Not installed, for the layer's unreadable list.
	pub(crate) fn gap(&self, cmd: &Cmd) -> String {
		if self.missing {
			format!("{} is not installed", cmd.name)
		} else if self.timed_out {
			format!(
				"{} ran past its {} second timeout here; run `{}` by hand",
				cmd.name,
				cmd.wait.as_secs(),
				cmd.as_typed()
			)
		} else {
			format!("{} did not run cleanly", cmd.name)
		}
	}
}

/// Run one command of the fixed list. The environment is cleared and only `LANG=C` is set, so
/// no key, token or proxy of the caller reaches the command, apart from the variables the
/// command names as its own. A command that runs past its timeout is killed; it is a process
/// this call started, and no other.
pub(crate) async fn run(cmd: &Cmd) -> Answer {
	if !Path::new(cmd.path).is_file() {
		return Answer::absent();
	}
	let mut command = Command::new(cmd.path);
	command
		.args(cmd.args)
		.env_clear()
		.env("LANG", "C")
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		// Leaving the timed-out future drops the child, and the drop kills it.
		.kill_on_drop(true);
	for name in cmd.inherit {
		if let Ok(value) = std::env::var(name) {
			command.env(name, value);
		}
	}
	let spawned = command.spawn();
	let child = match spawned {
		Ok(child) => child,
		Err(_) => return Answer::quiet(),
	};
	let waited = tokio::time::timeout(cmd.wait, child.wait_with_output()).await;
	match waited {
		Ok(Ok(out)) => {
			let mut text = String::from_utf8_lossy(&out.stdout).to_string();
			let err = String::from_utf8_lossy(&out.stderr);
			if !err.trim().is_empty() {
				text.push('\n');
				text.push_str(&err);
			}
			cap(&mut text);
			Answer {
				ran: out.status.success(),
				missing: false,
				timed_out: false,
				text,
			}
		}
		// Reading the pipes failed, or the timeout passed and the child was dropped.
		Ok(Err(_)) => Answer::quiet(),
		Err(_) => Answer {
			timed_out: true,
			..Answer::quiet()
		},
	}
}

/// What one layer saw, before the answer is rendered.
pub(crate) struct Layer {
	/// The action's own name, as `listeners`.
	pub(crate) name: &'static str,
	/// The header's words after the count, as `14 listening socket(s), 8 connection(s) out`.
	pub(crate) said: String,
	/// The table, flagged rows first and marked `! `, newest first where time is the point.
	pub(crate) rows: Vec<String>,
	/// How many rows were left out by the cap.
	pub(crate) left_out: usize,
	/// What this account could not read, each with what would read it.
	pub(crate) gaps: Vec<String>,
}

impl Layer {
	pub(crate) fn new(name: &'static str) -> Self {
		Self {
			name,
			said: String::new(),
			rows: Vec::new(),
			left_out: 0,
			gaps: Vec::new(),
		}
	}

	/// Cap the table: the first `most` rows are shown, the rest counted. Rows are already in
	/// the order the layer wants them read.
	pub(crate) fn capped(&mut self, most: usize) {
		if self.rows.len() > most {
			self.left_out = self.rows.len() - most;
			self.rows.truncate(most);
		}
	}

	/// The rows that stand out: the ones marked `! `. The summary of the quick layers reads
	/// these, and never the tables.
	pub(crate) fn flagged(&self) -> Vec<String> {
		self.rows
			.iter()
			.filter(|row| row.starts_with("! "))
			.cloned()
			.collect()
	}
}

/// How many rows of one table are shown.
pub(crate) const TABLE_ROWS: usize = 30;

/// A file's modification time as a Unix second, zero when the clock says something odd.
pub(crate) fn mtime(meta: &std::fs::Metadata) -> i64 {
	meta.modified()
		.ok()
		.and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
		.map(|passed| passed.as_secs() as i64)
		.unwrap_or(0)
}

/// The Unix second this run is at, for the windows a layer reads by.
pub(crate) fn now() -> i64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|passed| passed.as_secs() as i64)
		.unwrap_or(0)
}

/// The account names as uid to name, from `/etc/passwd`. A line the reader cannot parse is
/// left out; the accounts layer is where the file is read in full.
pub(crate) fn passwd_map() -> std::collections::BTreeMap<u32, String> {
	let mut map = std::collections::BTreeMap::new();
	if let Ok(text) = std::fs::read_to_string("/etc/passwd") {
		for line in text.lines() {
			let fields: Vec<&str> = line.split(':').collect();
			if fields.len() >= 7
				&& let Ok(uid) = fields[2].parse::<u32>()
			{
				map.entry(uid).or_insert_with(|| fields[0].to_string());
			}
		}
	}
	map
}

/// Cut the credentials out of a proxy's address: everything between `://` and `@` goes, and
/// only the host and the port are left. The tool has no use for them and never prints them.
pub(crate) fn cut_credentials(address: &str) -> String {
	let Some((scheme, rest)) = address.split_once("://") else {
		return address.to_string();
	};
	match rest.split_once('@') {
		Some((_, host)) => format!("{scheme}://[credentials cut]@{host}"),
		None => address.to_string(),
	}
}

/// The last lines of every answer: what could not be read, and the sentence that keeps the
/// reading honest. No answer calls the machine clean.
pub(crate) fn finish(mut out: String, layer: &Layer) -> String {
	out.push_str("\nunreadable: ");
	if layer.gaps.is_empty() {
		out.push_str("nothing, within what this account may read");
	} else {
		out.push_str(&layer.gaps.join("; "));
	}
	out.push_str(
		"\nThis is the machine telling on itself: a compromise at the kernel level can hide \
		 from every check it makes, and no run of this tool calls a machine clean.",
	);
	out
}

/// Render one layer's answer: the header with its counts, the table, and the last lines.
pub(crate) fn render(layer: &Layer, now: i64) -> String {
	let flagged = layer.flagged().len();
	let mut out = format!(
		"host_audit {} · asked {} · {}",
		layer.name,
		crate::loop_v1::tools::dates::stamp(now),
		layer.said
	);
	if flagged > 0 {
		out.push_str(&format!(" · {flagged} flagged"));
	}
	out.push('\n');
	for row in &layer.rows {
		out.push_str("  ");
		out.push_str(row);
		out.push('\n');
	}
	if layer.left_out > 0 {
		out.push_str(&format!(
			"  (+ {} more, left out by the cap)\n",
			layer.left_out
		));
	}
	if flagged == 0 {
		out.push_str("  nothing flagged in this layer\n");
	}
	finish(out, layer)
}

/// Cut a command's output at [`OUTPUT_CAP`], on a character's edge.
fn cap(text: &mut String) {
	if text.len() > OUTPUT_CAP {
		// A byte inside a character is not a place a string ends.
		let mut edge = OUTPUT_CAP;
		while !text.is_char_boundary(edge) {
			edge -= 1;
		}
		text.truncate(edge);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn output_is_cut_on_a_characters_edge() {
		let mut text = "€".repeat(133_334);
		text.push_str(" and more after the cap");
		cap(&mut text);
		assert_eq!(text.len(), OUTPUT_CAP - 1);
		assert!(text.ends_with('€'));
		let mut short = "short".to_string();
		cap(&mut short);
		assert_eq!(short, "short");
	}

	#[test]
	fn a_command_inherits_nothing_unless_it_names_what_it_does() {
		let plain = Cmd::new("a listing", "/usr/bin/true", &[], 5);
		assert!(plain.inherit.is_empty());
		let session = plain
			.inheriting(&["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"])
			.inherit;
		assert_eq!(session, ["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"]);
	}
}
