//! Notes the model keeps between sessions, a ledger of what each run cost and did, and the
//! sources: what a tool fetched, kept so that a report can cite it.
//!
//! All are in one SQLite file, `memory.db`, under the user's data directory. Nothing in it is
//! a prompt or a reply: a note is text the model chose to save, the ledger holds counts, and a
//! source is what a tool fetched, a dated snapshot with a number. Every query is checked against
//! the real schema when the crate is built, from the metadata in `.sqlx/`, so a column that
//! moves is a compile error and not a surprise at runtime.
//!
//! The file is opened on the first prompt of a run, so starting the harness costs nothing here.
//! When it cannot be opened the harness runs as it did before and says so once. `[memory]
//! enabled = false` in a config file keeps it closed.

mod ach;
mod cite;
mod cli;
mod decisions;
mod dossier;
// The games' rows are written by the engine and read by `refinery wargame`; the write half is
// the TUI's `/game` step to reach, so its not-yet-called warnings are stilled at the module.
#[allow(
	dead_code,
	reason = "the wargame's engine and its TUI step write games through these"
)]
mod games;
mod ledger;
mod notes;
mod source_tools;
mod sources;
mod tools;
mod watches;

// The cells are named by the tests and by the bench, which build a matrix by hand; the tools
// pass the matrix whole.
pub(crate) use ach::{AchEvidence, AchHypothesis, AchMatrix, AchRating};
pub(crate) use cite::{Checked, check as check_citations};
pub(crate) use decisions::Decision;
// The pieces a decision is made of are named by the tests that build one by hand; the code
// passes the decision whole.
#[cfg(test)]
pub(crate) use decisions::{Criterion, KeptScore};
pub(crate) use dossier::{
	DossierAdd, DossierLink, DossierQuery, Neighbour, Neighbourhood, RelationLine,
	cited_number, resolve_entity,
};
pub(crate) use games::{
	Analysis, BrokenAssumption, GameRow, Indicator, NewGame, NewMove, NewSide, RulingWord,
	StoredMove, StoredSide,
};
pub(crate) use ledger::{LedgerHook, ToolMarks};
pub(crate) use source_tools::{SourceOpen, SourceSearch, SourceSearchArgs, source_search_in};
pub(crate) use sources::{NewSource, Origin, Source, Stored, Unit, blocks, pattern};
pub(crate) use tools::{Recall, RecallArgs, Remember, recall_in};
pub(crate) use watches::{Seen, Watch, WatchKind};
// The rows a test builds a neighbourhood of; the lib itself never names them outside `dossier`.
#[cfg(test)]
pub(crate) use dossier::{DossierEntity, DossierRelation};

use std::{
	collections::HashMap,
	path::Path,
	sync::{Arc, RwLock},
	time::{Duration, SystemTime, UNIX_EPOCH},
};

use sqlx::{
	SqlitePool,
	sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};

use crate::{
	Result,
	loop_v1::{
		dotenv::{Env, user_data_dir},
		tools::civil_from_days,
	},
};

/// `refinery memory`: the command's code is the process's.
pub fn run_memory_cli(args: &[String]) -> std::process::ExitCode {
	cli::run(args)
}

/// How long a write waits for another tab's to end.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// Tabs and workers record at once, so a few connections are kept open.
const CONNECTIONS: u32 = 4;

/// Who a note is for: this workspace, or every one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub(crate) enum Scope {
	Workspace,
	Global,
}

impl Scope {
	/// The word `remember` takes for it.
	fn parse(word: &str) -> Option<Self> {
		match word.trim().to_ascii_lowercase().as_str() {
			"workspace" | "project" => Some(Self::Workspace),
			"global" | "user" => Some(Self::Global),
			_ => None,
		}
	}

	pub(crate) fn name(self) -> &'static str {
		match self {
			Self::Workspace => "workspace",
			Self::Global => "global",
		}
	}
}

/// What a note holds. The model names it when it saves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub(crate) enum Kind {
	Fact,
	HowTo,
	Decision,
	Preference,
}

impl Kind {
	fn parse(word: &str) -> Option<Self> {
		match word.trim().to_ascii_lowercase().replace('-', "_").as_str() {
			"fact" => Some(Self::Fact),
			"how_to" | "howto" | "recipe" | "procedure" => Some(Self::HowTo),
			"decision" => Some(Self::Decision),
			"preference" => Some(Self::Preference),
			_ => None,
		}
	}

	pub(crate) fn name(self) -> &'static str {
		match self {
			Self::Fact => "fact",
			Self::HowTo => "how_to",
			Self::Decision => "decision",
			Self::Preference => "preference",
		}
	}
}

/// How a tool call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
pub(crate) enum Outcome {
	#[sqlx(rename = "ok")]
	Ok,
	#[sqlx(rename = "error")]
	Error,
	#[sqlx(rename = "denied")]
	Denied,
}

/// One note, as `recall`, `/memory` and `refinery memory` show it.
pub(crate) struct Note {
	pub id: i64,
	pub scope: Scope,
	pub kind: Kind,
	pub text: String,
	pub origin: String,
	pub updated_at: String,
	pub recalled: i64,
}

impl Note {
	/// `#12 [decision · workspace] the note (where it came from, 2026-12-04)`, and how many
	/// times it was found before.
	pub(crate) fn line(&self) -> String {
		let saved =
			date_of(&self.updated_at).map_or_else(String::new, |date| format!(", {date}"));
		let found = if self.recalled > 0 {
			format!("; found {} before", times(self.recalled))
		} else {
			String::new()
		};
		format!(
			"#{} [{} · {}] {} ({}{saved}{found})",
			self.id,
			self.kind.name(),
			self.scope.name(),
			self.text,
			self.origin,
		)
	}
}

/// The date a timestamp starts with, when it starts with one.
pub(crate) fn date_of(stamp: &str) -> Option<&str> {
	stamp
		.get(..10)
		.filter(|date| date.starts_with(|c: char| c.is_ascii_digit()))
}

/// Now, as `2026-12-04T18:03:11Z`.
pub(crate) fn now() -> String {
	stamp(unix_now())
}

/// Now, that many seconds earlier, in the same form.
fn stamp_before(seconds: i64) -> String {
	stamp(unix_now().saturating_sub(seconds))
}

fn unix_now() -> i64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|passed| passed.as_secs() as i64)
		.unwrap_or(0)
}

/// A Unix time in seconds, as `2026-12-04T18:03:11Z`.
fn stamp(unix: i64) -> String {
	let (year, month, day) = civil_from_days(unix.div_euclid(86_400));
	let clock = unix.rem_euclid(86_400);
	format!(
		"{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
		clock / 3_600,
		clock % 3_600 / 60,
		clock % 60
	)
}

/// The open memory file.
pub(crate) struct Store {
	pool: SqlitePool,
	/// The workspace whose notes this file serves, and whose runs it records.
	workspace: String,
	/// The ledger's row for each tab of this run, made the first time the tab records.
	sessions: tokio::sync::Mutex<HashMap<Option<u64>, i64>>,
}

impl Store {
	/// Open the file, making it and its directory when they are missing, and bring its tables up
	/// to date.
	pub(crate) async fn open(path: &Path, workspace: &str) -> Result<Self> {
		if let Some(dir) = path.parent() {
			std::fs::create_dir_all(dir)?;
		}
		let options = SqliteConnectOptions::new()
			.filename(path)
			.create_if_missing(true)
			.journal_mode(SqliteJournalMode::Wal)
			.synchronous(SqliteSynchronous::Normal)
			.foreign_keys(true)
			.busy_timeout(BUSY_TIMEOUT)
			// The write-ahead log is cut back to this size after each checkpoint, so the file does not
			// keep its high-water mark on disk.
			.pragma("journal_size_limit", "1048576");
		let pool = SqlitePoolOptions::new()
			.max_connections(CONNECTIONS)
			.connect_with(options)
			.await?;
		sqlx::migrate!().run(&pool).await?;
		Ok(Self::on(pool, workspace))
	}

	/// A store over a pool whose tables are already in place.
	pub(crate) fn on(pool: SqlitePool, workspace: &str) -> Self {
		Self {
			pool,
			workspace: workspace.to_string(),
			sessions: tokio::sync::Mutex::new(HashMap::new()),
		}
	}

	/// Where the file is, as a person reads it.
	pub(crate) fn path(&self) -> String {
		self.pool
			.connect_options()
			.get_filename()
			.display()
			.to_string()
	}

	/// The `workspace` column a note of `scope` is saved under.
	fn workspace_of(&self, scope: Scope) -> &str {
		match scope {
			Scope::Workspace => &self.workspace,
			Scope::Global => "",
		}
	}
}

/// What came of opening the file.
pub(crate) enum Opened {
	Ready(Arc<Store>),
	Off(String),
}

enum Memory {
	/// No configuration has spoken for it yet.
	Unset,
	/// Off for the rest of this run. The sentence says why, and is shown once.
	Off {
		reason: String,
		shown: bool,
	},
	Open(Arc<Store>),
}

static MEMORY: RwLock<Memory> = RwLock::new(Memory::Unset);
/// Two tabs can meet the first prompt at once; one of them opens the file.
static OPENING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn memory() -> std::sync::RwLockWriteGuard<'static, Memory> {
	MEMORY.write().unwrap_or_else(|error| error.into_inner())
}

/// Read the configuration, once. A file that is off stays off for the run; one that is on opens
/// on the first prompt.
pub(crate) fn configure(env: &Env) {
	// Tests come with their own file or with none.
	#[cfg(test)]
	let _ = env;
	#[cfg(not(test))]
	if !env.memory.enabled {
		let mut memory = memory();
		if matches!(&*memory, Memory::Unset) {
			*memory = Memory::Off {
				reason: "`[memory] enabled = false` in the configuration: no note is saved, and this run is not recorded".to_string(),
				shown: false,
			};
		}
	}
}

/// The open file, for the hooks, the tools and the commands. `None` before the first prompt has
/// opened it, and in a run that has none.
pub(crate) fn open_store() -> Option<Arc<Store>> {
	match &*MEMORY.read().unwrap_or_else(|error| error.into_inner()) {
		Memory::Open(store) => Some(Arc::clone(store)),
		_ => None,
	}
}

/// Why there is no open file, for a tool or a command that wanted one.
pub(crate) fn closed_reason() -> String {
	match &*MEMORY.read().unwrap_or_else(|error| error.into_inner()) {
		Memory::Off { reason, .. } => reason.clone(),
		Memory::Unset => "the memory file is not open in this run".to_string(),
		Memory::Open(_) => String::new(),
	}
}

/// Open the memory file for this run, if it is not open. A second call finds it as the first left
/// it.
pub(crate) async fn open() -> Opened {
	if let Some(store) = open_store() {
		return Opened::Ready(store);
	}
	let _turn = OPENING.lock().await;
	if let Some(store) = open_store() {
		return Opened::Ready(store);
	}
	if let Memory::Off { reason, .. } =
		&*MEMORY.read().unwrap_or_else(|error| error.into_inner())
	{
		return Opened::Off(reason.clone());
	}
	// Tests come with their own file or with none. None of them touches the user's.
	if cfg!(test) {
		return Opened::Off("the memory file is not opened by a test".to_string());
	}
	let file = memory_file();
	let host = &*crate::loop_v1::tools::workspace::WORKSPACE_ROOT;
	match Store::open(&file, &host.to_string_lossy()).await {
		Ok(store) => {
			let store = Arc::new(store);
			*memory() = Memory::Open(Arc::clone(&store));
			Opened::Ready(store)
		}
		Err(error) => {
			let reason = format!(
				"memory is off for this run: {} could not be opened ({error})",
				file.display()
			);
			*memory() = Memory::Off {
				reason: reason.clone(),
				shown: false,
			};
			Opened::Off(reason)
		}
	}
}

/// Where this run keeps its memory file.
pub(crate) fn memory_file() -> std::path::PathBuf {
	user_data_dir()
		.unwrap_or_else(|| std::env::temp_dir().join("refinery"))
		.join("memory.db")
}

/// `1 note`, `46 calls`, `1,234 tool calls`.
pub(crate) fn counted(n: i64, what: &str) -> String {
	if n == 1 {
		return format!("1 {what}");
	}
	// Thousands by commas, as the token counts are shown.
	let digits = n.abs().to_string();
	let mut grouped = String::new();
	for (at, digit) in digits.chars().enumerate() {
		if at > 0 && (digits.len() - at).is_multiple_of(3) {
			grouped.push(',');
		}
		grouped.push(digit);
	}
	format!("{grouped} {what}s")
}

/// `once`, `twice`, `3 times`.
pub(crate) fn times(n: i64) -> String {
	match n {
		1 => "once".to_string(),
		2 => "twice".to_string(),
		n => format!("{n} times"),
	}
}

/// What the model reads before a tab's first prompt: the notes that matched it.
pub(crate) fn preamble(notes: &[Note]) -> String {
	let mut out = String::from(
		"Notes saved in earlier sessions that match this request. They may be stale: check them \
		 against what you see before relying on them.\n\n",
	);
	for note in notes {
		out.push_str(&note.line());
		out.push('\n');
	}
	out.push('\n');
	out
}

/// The sentence that says why memory is off, the first time it is asked for.
pub(crate) fn take_notice() -> Option<String> {
	let mut memory = memory();
	match &mut *memory {
		Memory::Off { reason, shown } if !*shown => {
			*shown = true;
			Some(reason.clone())
		}
		_ => None,
	}
}

/// A write failed. The rest of the run goes without the ledger, and the TUI is told once.
fn fail(what: &str, error: impl std::fmt::Display) {
	let mut memory = memory();
	if matches!(&*memory, Memory::Open(_)) {
		*memory = Memory::Off {
			reason: format!("memory stopped recording this run: {what} ({error})"),
			shown: false,
		};
	}
}

/// A file for a test to write through the hooks and the tools.
#[cfg(test)]
pub(crate) fn install_for_tests(store: Arc<Store>) {
	*memory() = Memory::Open(store);
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
	*memory() = Memory::Unset;
}

/// The one installed file is shared by every test, so the tests that change it take turns.
#[cfg(test)]
pub(crate) static TAKEN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_preamble_puts_the_stale_warning_in_front_of_the_notes() {
		let note = |id: i64, text: &str, updated_at: &str| Note {
			id,
			scope: Scope::Global,
			kind: Kind::HowTo,
			text: text.to_string(),
			origin: "the user".to_string(),
			updated_at: updated_at.to_string(),
			recalled: 0,
		};
		assert_eq!(
			preamble(&[]),
			"Notes saved in earlier sessions that match this request. They may be stale: check them against what you see before relying on them.\n\n\n"
		);
		let text = preamble(&[
			note(3, "run `cargo fmt` first", "2026-12-01T10:00:00Z"),
			note(4, "answers end with a summary", "2026-12-02T10:00:00Z"),
		]);
		assert_eq!(
			text,
			"Notes saved in earlier sessions that match this request. They may be stale: check them against what you see before relying on them.\n\n\
			 #3 [how_to · global] run `cargo fmt` first (the user, 2026-12-01)\n\
			 #4 [how_to · global] answers end with a summary (the user, 2026-12-02)\n\n"
		);
	}

	#[test]
	fn a_timestamp_is_its_date_and_the_clock() {
		let stamp = now();
		assert_eq!(stamp.len(), 20, "{stamp}");
		assert!(stamp.ends_with('Z'), "{stamp}");
		assert_eq!(&stamp[4..5], "-");
		assert_eq!(&stamp[10..11], "T");
		assert_eq!(date_of(&stamp), Some(&stamp[..10]));
		assert_eq!(date_of("not a date"), None);
	}

	#[test]
	fn one_is_singular_and_two_is_not() {
		assert_eq!(counted(1, "note"), "1 note");
		assert_eq!(counted(0, "note"), "0 notes");
		assert_eq!(counted(2, "note"), "2 notes");
		assert_eq!(counted(46, "tool call"), "46 tool calls");
		assert_eq!(counted(1_234, "call"), "1,234 calls");
		assert_eq!(times(0), "0 times");
		assert_eq!(times(1), "once");
		assert_eq!(times(2), "twice");
		assert_eq!(times(7), "7 times");
	}

	#[test]
	fn the_words_a_call_takes_for_scope_and_kind() {
		assert_eq!(Scope::parse(" Project "), Some(Scope::Workspace));
		assert_eq!(Scope::parse("GLOBAL"), Some(Scope::Global));
		assert_eq!(Scope::parse("everywhere"), None);
		assert_eq!(Kind::parse("how-to"), Some(Kind::HowTo));
		assert_eq!(Kind::parse("Decision"), Some(Kind::Decision));
		assert_eq!(Kind::parse("thought"), None);
		assert_eq!(Kind::HowTo.name(), "how_to");
	}

	#[tokio::test]
	#[allow(
		clippy::await_holding_lock,
		reason = "serializes test access to the one installed file"
	)]
	async fn without_an_installed_file_a_test_is_told_so_and_nothing_is_opened() {
		let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
		reset_for_tests();
		assert!(open_store().is_none());
		let Opened::Off(reason) = open().await else {
			panic!("a test must not open the user's memory file");
		};
		assert!(reason.contains("not opened by a test"), "{reason}");
		reset_for_tests();
	}
}
