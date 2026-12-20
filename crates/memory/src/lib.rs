#![forbid(unsafe_code)]

//! Notes the model keeps between sessions, a ledger of what each run cost and did, the sources:
//! what a tool fetched, kept so that a report can cite it, and the conversations, so that a
//! later run can take one up again.
//!
//! All are in one SQLite file, `memory.db`, under the user's data directory. A note is text the
//! model chose to save, the ledger holds counts, and a source is what a tool fetched, a dated
//! snapshot with a number. A conversation is the one thing in the file that holds prompts and
//! replies, in plain text, with a key of the run that came back in them taken out; `[memory]`
//! conversations = false` saves none of them. Every query is
//! checked against the real schema when the crate is built, from the metadata in `.sqlx/`, so a
//! column that moves is a compile error and not a surprise at runtime.
//!
//! The file is opened on the first prompt of a run, so starting the harness costs nothing here.
//! When it cannot be opened the harness runs as it did before and says so once. `[memory]
//! enabled = false` in a config file keeps it closed.

mod ach;
pub mod cite;
mod conversations;
mod decisions;
mod dossier;
mod games;
mod ledger;
mod notes;
mod source_tools;
mod sources;
mod tools;
mod watches;

// The cells are named by the tests and by the bench, which build a matrix by hand; the tools
// pass the matrix whole.
pub use ach::{AchEvidence, AchHypothesis, AchMatrix, AchRating};
pub use cite::{Checked, check as check_citations};
pub use conversations::{Conversation, Listed, Written};
pub use decisions::Decision;
// The pieces a decision is made of are named by the tests that build one by hand; the code
// passes the decision whole.
#[cfg(any(test, feature = "test-support"))]
pub use decisions::{Criterion, KeptScore};
pub use dossier::{
	DossierAdd, DossierLink, DossierQuery, Neighbour, Neighbourhood, RelationLine,
	cited_number, resolve_entity,
};
pub use games::{
	Analysis, BrokenAssumption, GameRow, Indicator, NewGame, NewMove, NewSide, RulingWord,
	StoredMove, StoredSide,
};
pub use ledger::{Attempt, AttemptRecord, LedgerHook, ToolMarks};
pub use source_tools::{SourceOpen, SourceSearch, SourceSearchArgs, source_search_in};
pub use sources::{NewSource, Origin, Source, Stored, Unit, blocks, pattern};
pub use tools::{Recall, RecallArgs, Remember, recall_in};
pub use watches::{Seen, Watch, WatchKind};
// The rows a test builds a neighbourhood of; the lib itself never names them outside `dossier`.
#[cfg(any(test, feature = "test-support"))]
pub use dossier::{DossierEntity, DossierRelation};

use std::{
	collections::HashMap,
	path::Path,
	sync::{
		Arc, RwLock,
		atomic::{AtomicBool, Ordering},
	},
	time::{Duration, SystemTime, UNIX_EPOCH},
};

use sqlx::{
	SqlitePool,
	sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};

use refinery_base::error::Context as _;
use refinery_base::{
	Result,
	dates::civil_from_days,
	dotenv::{Env, user_data_dir},
};

/// How long a write waits for another tab's to end.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// Tabs and workers record at once, so a few connections are kept open.
const CONNECTIONS: u32 = 4;

/// The migrations, named once: `Store::open` and the tests that build a pool bring it up
/// with this.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

/// Who a note is for: this workspace, or every one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum Scope {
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

	pub fn name(self) -> &'static str {
		match self {
			Self::Workspace => "workspace",
			Self::Global => "global",
		}
	}
}

/// What a note holds. The model names it when it saves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum Kind {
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

	pub fn name(self) -> &'static str {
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
pub struct Note {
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
	pub fn line(&self) -> String {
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
pub fn date_of(stamp: &str) -> Option<&str> {
	stamp
		.get(..10)
		.filter(|date| date.starts_with(|c: char| c.is_ascii_digit()))
}

/// Now, as `2026-12-04T18:03:11Z`.
pub fn now() -> String {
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
pub struct Store {
	pool: SqlitePool,
	/// The workspace whose notes this file serves, and whose runs it records.
	pub workspace: String,
	/// The ledger's row for each tab of this run, made the first time the tab records.
	sessions: tokio::sync::Mutex<HashMap<Option<u64>, i64>>,
}

impl Store {
	/// Open the file, making it and its directory when they are missing, and bring its tables up
	/// to date.
	pub fn open<'a>(
		path: &'a Path,
		workspace: &'a str,
	) -> refinery_base::BoxedFuture<'a, Result<Self>> {
		std::boxed::Box::pin(Self::open_chain(path, workspace))
	}

	async fn open_chain(path: &Path, workspace: &str) -> Result<Self> {
		if let Some(dir) = path.parent() {
			std::fs::create_dir_all(dir)?;
			#[cfg(unix)]
			{
				use std::os::unix::fs::PermissionsExt;
				// The directory holds the conversations and the ledger in plain text: it is the
				// user's alone.
				let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
			}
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
			.await
			.kept()?;
		MIGRATOR.run(&pool).await.kept()?;
		#[cfg(unix)]
		set_private(path);
		Ok(Self::on(pool, workspace))
	}

	/// A store over a pool whose tables are already in place.
	pub fn on(pool: SqlitePool, workspace: &str) -> Self {
		Self {
			pool,
			workspace: workspace.to_string(),
			sessions: tokio::sync::Mutex::new(HashMap::new()),
		}
	}

	/// Where the file is, as a person reads it.
	pub fn path(&self) -> String {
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

/// The store's files are the user's alone, and are made so on every open: the database, its
/// write-ahead log and its shared-memory file each hold a conversation or a ledger of this
/// machine, and a store an older build made at the default mode is brought in line here. A
/// mode that cannot be set is left alone rather than keeping the session from its memory; the
/// next open sets it again.
#[cfg(unix)]
fn set_private(path: &Path) {
	use std::os::unix::fs::PermissionsExt;
	let name = path
		.file_name()
		.map(|name| name.to_os_string())
		.unwrap_or_default();
	let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
	let mut beside = name.clone();
	beside.push("-wal");
	let log = dir.join(&beside);
	beside = name;
	beside.push("-shm");
	let shm = dir.join(&beside);
	for file in [path.to_path_buf(), log, shm] {
		let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
	}
}

/// What came of opening the file.
pub enum Opened {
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
pub fn configure(env: &Env) {
	// Tests come with their own file or with none.
	#[cfg(test)]
	let _ = env;
	#[cfg(not(test))]
	{
		CONVERSATIONS.store(env.memory.conversations, Ordering::Relaxed);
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
}

/// Whether a tab's conversation is kept in the file. On until `[memory] conversations = false`.
static CONVERSATIONS: AtomicBool = AtomicBool::new(true);

/// Whether a tab's conversation is kept in the file for this run.
pub fn conversations_enabled() -> bool {
	CONVERSATIONS.load(Ordering::Relaxed)
}

/// The open file, for the hooks, the tools and the commands. `None` before the first prompt has
/// opened it, and in a run that has none.
pub fn open_store() -> Option<Arc<Store>> {
	match &*MEMORY.read().unwrap_or_else(|error| error.into_inner()) {
		Memory::Open(store) => Some(Arc::clone(store)),
		_ => None,
	}
}

/// Why there is no open file, for a tool or a command that wanted one.
pub fn closed_reason() -> String {
	match &*MEMORY.read().unwrap_or_else(|error| error.into_inner()) {
		Memory::Off { reason, .. } => reason.clone(),
		Memory::Unset => "the memory file is not open in this run".to_string(),
		Memory::Open(_) => String::new(),
	}
}

/// Open the memory file for this run, if it is not open. A second call finds it as the first left
/// it.
pub async fn open() -> Opened {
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
	let host = &*refinery_base::WORKSPACE_ROOT;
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
pub fn memory_file() -> std::path::PathBuf {
	user_data_dir()
		.unwrap_or_else(|| std::env::temp_dir().join("refinery"))
		.join("memory.db")
}

/// `1 note`, `46 calls`, `1,234 tool calls`.
pub fn counted(n: i64, what: &str) -> String {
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
pub fn times(n: i64) -> String {
	match n {
		1 => "once".to_string(),
		2 => "twice".to_string(),
		n => format!("{n} times"),
	}
}

/// What the model reads before a tab's first prompt: the notes that matched it.
pub fn preamble(notes: &[Note]) -> String {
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
pub fn take_notice() -> Option<String> {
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
pub fn fail(what: &str, error: impl std::fmt::Display) {
	let mut memory = memory();
	if matches!(&*memory, Memory::Open(_)) {
		*memory = Memory::Off {
			reason: format!("memory stopped recording this run: {what} ({error})"),
			shown: false,
		};
	}
}

/// A file for a test to write through the hooks and the tools.
#[cfg(any(test, feature = "test-support"))]
pub fn install_for_tests(store: Arc<Store>) {
	*memory() = Memory::Open(store);
}

#[cfg(any(test, feature = "test-support"))]
pub fn reset_for_tests() {
	*memory() = Memory::Unset;
}

/// The one installed file is shared by every test, so the tests that change it take turns.
#[cfg(any(test, feature = "test-support"))]
pub static TAKEN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests;
