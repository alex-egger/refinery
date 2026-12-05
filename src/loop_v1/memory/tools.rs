//! `recall` and `remember`: the model's side of the notes. The model can save one, change one
//! by its number, and read them. Only the user can remove one.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Kind, Scope, Store, closed_reason, open_store};

/// The most notes one `recall` returns.
const MAX_RECALL: usize = 10;
/// The most one note holds.
const MAX_NOTE_CHARS: usize = 2_000;

#[derive(Debug, Clone, Deserialize)]
pub struct RecallArgs {
	/// Words the notes should contain.
	pub query: String,
	/// The most notes to return: five unless asked, never more than ten.
	#[serde(default)]
	pub limit: Option<usize>,
	/// Only notes of this kind.
	#[serde(default)]
	pub kind: Option<String>,
}

pub struct Recall;

impl Tool for Recall {
	const NAME: &'static str = "recall";
	type Error = ToolExecutionError;
	type Args = RecallArgs;
	type Output = String;

	fn description(&self) -> String {
		"Notes saved in earlier sessions that match the words. They may be stale: check before relying on one."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"query":{"type":"string","description":"The words a note should contain"},
			"limit":{"type":"integer","description":"The most notes to return; 5 unless asked, 10 at most"},
			"kind":{"type":"string","enum":["fact","how_to","decision","preference"],"description":"Only notes of this kind"}
		},"required":["query"]})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let store = open_store().ok_or_else(|| ToolExecutionError::other(closed_reason()))?;
		recall_in(&args, &store).await
	}
}

/// The tool's answer for one store, so a test can give its own.
pub(crate) async fn recall_in(
	args: &RecallArgs,
	store: &Store,
) -> Result<String, ToolExecutionError> {
	if args.query.trim().is_empty() {
		return Err(ToolExecutionError::other(
			"recall needs the `query`: the words a note should contain",
		));
	}
	let kind = kind_of(args.kind.as_deref())?;
	let limit = args.limit.unwrap_or(5).clamp(1, MAX_RECALL);
	let notes = store
		.search(&args.query, kind, limit)
		.await
		.map_err(could_not_search)?;
	if notes.is_empty() {
		let of_kind = kind.map_or(String::new(), |kind| format!(" of kind {}", kind.name()));
		return Ok(format!(
			"recall: no note here has those words{of_kind}. Save what is worth keeping with `remember`.\n"
		));
	}
	let mut out = format!(
		"recall: {} note(s), the best first. They may be stale: check before relying on them.\n",
		notes.len()
	);
	for note in &notes {
		out.push_str(&note.line());
		out.push('\n');
	}
	Ok(out)
}

#[derive(Debug, Clone, Deserialize)]
pub struct RememberArgs {
	/// The note as it should read next time: a sentence or two that makes sense on its own.
	pub text: String,
	/// `fact`, `how_to`, `decision`, or `preference`.
	pub kind: String,
	/// Where it was learned: `the user`, a file, a command.
	pub origin: String,
	/// `workspace` for this one, `global` for every one. `workspace` unless named.
	#[serde(default)]
	pub scope: Option<String>,
	/// A note's number, to change that note instead of adding one.
	#[serde(default)]
	pub id: Option<i64>,
}

pub struct Remember;

impl Tool for Remember {
	const NAME: &'static str = "remember";
	type Error = ToolExecutionError;
	type Args = RememberArgs;
	type Output = String;

	fn description(&self) -> String {
		"Keep a note for later sessions: a decision that was made, how something is done here, a fact the repo does not state, a preference the user expressed."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"text":{"type":"string","description":"The note, in a sentence or two"},
			"kind":{"type":"string","enum":["fact","how_to","decision","preference"],"description":"What it holds"},
			"origin":{"type":"string","description":"Where it was learned: the user, a file, a command"},
			"scope":{"type":"string","enum":["workspace","global"],"description":"workspace for this one (default), global for every one"},
			"id":{"type":"integer","description":"A note's number, to change that note instead"}
		},"required":["text","kind","origin"]})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let store = open_store().ok_or_else(|| ToolExecutionError::other(closed_reason()))?;
		remember_in(&args, &store).await
	}
}

/// The tool's answer for one store, so a test can give its own.
pub(crate) async fn remember_in(
	args: &RememberArgs,
	store: &Store,
) -> Result<String, ToolExecutionError> {
	let text = args.text.trim();
	if text.is_empty() {
		return Err(ToolExecutionError::other(
			"remember needs the `text`: what to keep",
		));
	}
	let held = text.chars().count();
	if held > MAX_NOTE_CHARS {
		return Err(ToolExecutionError::other(format!(
			"a note is at most {MAX_NOTE_CHARS} characters; this one is {held}"
		)));
	}
	let kind = kind_of(Some(&args.kind))?
		.ok_or_else(|| ToolExecutionError::other("remember needs the `kind` of the note"))?;
	let origin = args.origin.trim();
	if origin.is_empty() {
		return Err(ToolExecutionError::other(
			"remember needs the `origin`: where this was learned, so that it can be checked later",
		));
	}
	let scope = match args.scope.as_deref().map(str::trim) {
		None | Some("") => Scope::Workspace,
		Some(word) => Scope::parse(word).ok_or_else(|| {
			ToolExecutionError::other(format!(
				"`{word}` is not a scope: `workspace` or `global`"
			))
		})?,
	};
	if let Some(id) = args.id {
		let changed = store
			.replace(id, kind, text, origin)
			.await
			.map_err(could_not_save)?;
		if !changed {
			return Err(ToolExecutionError::other(format!(
				"there is no note #{id} here to change"
			)));
		}
		return Ok(format!(
			"remember: changed #{id} ({} · {})\n{text}\n",
			kind.name(),
			scope.name()
		));
	}
	let saved = store
		.remember(scope, kind, text, origin)
		.await
		.map_err(could_not_save)?;
	let came = if saved.existed {
		"already saved"
	} else {
		"saved"
	};
	Ok(format!(
		"remember: {came} as #{} ({} · {})\n",
		saved.id,
		kind.name(),
		scope.name()
	))
}

/// The kind a call names, or `None` when it names none.
fn kind_of(word: Option<&str>) -> Result<Option<Kind>, ToolExecutionError> {
	match word.map(str::trim).filter(|word| !word.is_empty()) {
		None => Ok(None),
		Some(word) => Kind::parse(word).map(Some).ok_or_else(|| {
			ToolExecutionError::other(format!(
				"`{word}` is not a kind of note: fact, how_to, decision, or preference"
			))
		}),
	}
}

fn could_not_search(error: sqlx::Error) -> ToolExecutionError {
	ToolExecutionError::other(format!("the notes could not be searched: {error}"))
}

fn could_not_save(error: sqlx::Error) -> ToolExecutionError {
	// The same words are one note: of the ways a save can fail, that is the likely one.
	if let sqlx::Error::Database(ref database) = error
		&& database.is_unique_violation()
	{
		return ToolExecutionError::other(
			"another note of this scope says exactly that; its number came back when it was saved",
		);
	}
	ToolExecutionError::other(format!("the note could not be saved: {error}"))
}

#[cfg(test)]
mod tests {
	use sqlx::SqlitePool;

	use super::*;
	use crate::loop_v1::memory::{TAKEN, reset_for_tests};

	fn app(pool: SqlitePool) -> Store {
		Store::on(pool, "/work/app")
	}

	fn note(text: &str, kind: &str, origin: &str) -> RememberArgs {
		RememberArgs {
			text: text.to_string(),
			kind: kind.to_string(),
			origin: origin.to_string(),
			scope: None,
			id: None,
		}
	}

	fn recall(query: &str, kind: Option<&str>) -> RecallArgs {
		RecallArgs {
			query: query.to_string(),
			limit: None,
			kind: kind.map(str::to_string),
		}
	}

	async fn says<T: std::fmt::Debug>(result: Result<T, ToolExecutionError>) -> String {
		match result {
			Ok(_) => panic!("the call was followed: {result:?}"),
			Err(error) => error.to_string(),
		}
	}

	#[sqlx::test]
	async fn a_note_is_saved_then_recalled_with_its_number(pool: SqlitePool) {
		let store = app(pool);
		let found = recall_in(&recall("sqlite", None), &store).await.unwrap();
		assert_eq!(
			found,
			"recall: no note here has those words. Save what is worth keeping with `remember`.\n"
		);

		let saved = remember_in(
			&note("  the ledger is one SQLite file  ", "decision", "the user"),
			&store,
		)
		.await
		.unwrap();
		assert_eq!(saved, "remember: saved as #1 (decision · workspace)\n");
		let again = remember_in(
			&note("the ledger is one SQLite file", "fact", "a file"),
			&store,
		)
		.await
		.unwrap();
		assert_eq!(
			again, "remember: already saved as #1 (fact · workspace)\n",
			"the same words are one note, whichever kind the second call names"
		);

		let saved_on = store.recent(1).await.unwrap().remove(0).updated_at[..10].to_string();
		let found = recall_in(
			&RecallArgs {
				limit: Some(50),
				..recall("ledger file", Some("decision"))
			},
			&store,
		)
		.await
		.unwrap();
		assert_eq!(
			found,
			format!(
				"recall: 1 note(s), the best first. They may be stale: check before relying on them.\n\
				 #1 [decision · workspace] the ledger is one SQLite file (the user, {saved_on})\n"
			)
		);
		assert!(
			recall_in(&recall("ledger", Some("how_to")), &store)
				.await
				.unwrap()
				.starts_with("recall: no note")
		);
	}

	#[sqlx::test]
	async fn a_note_is_changed_by_its_number_and_never_made_twice(pool: SqlitePool) {
		let store = app(pool);
		remember_in(
			&note("deploys go out on fridays", "decision", "standup"),
			&store,
		)
		.await
		.unwrap();
		remember_in(
			&note(
				"releases are tagged by the release script",
				"how-to",
				"RELEASING.md",
			),
			&store,
		)
		.await
		.unwrap();
		let mut change = note("deploys go out on tuesdays", "decision", "standup");
		change.id = Some(1);
		assert_eq!(
			remember_in(&change, &store).await.unwrap(),
			"remember: changed #1 (decision · workspace)\ndeploys go out on tuesdays\n"
		);
		assert_eq!(
			store.recent(5).await.unwrap().len(),
			2,
			"changed, not added"
		);

		change.id = Some(99);
		assert_eq!(
			says(remember_in(&change, &store).await).await,
			"there is no note #99 here to change"
		);
		let mut clash = note("deploys go out on tuesdays", "decision", "standup");
		clash.id = Some(2);
		assert!(
			says(remember_in(&clash, &store).await)
				.await
				.contains("another note of this scope says exactly that")
		);
	}

	#[sqlx::test]
	async fn a_call_that_cannot_be_followed_says_what_is_missing(pool: SqlitePool) {
		let store = app(pool);
		assert!(
			says(recall_in(&recall("   ", None), &store).await)
				.await
				.contains("recall needs the `query`")
		);
		assert!(
			says(recall_in(&recall("ledger", Some("thought")), &store).await)
				.await
				.contains("`thought` is not a kind of note")
		);

		for (args, wanted) in [
			(note("  ", "fact", "the user"), "remember needs the `text`"),
			(
				note("x".repeat(MAX_NOTE_CHARS + 1).as_str(), "fact", "the user"),
				"at most 2000 characters",
			),
			(
				note("a note", "guess", "the user"),
				"`guess` is not a kind of note",
			),
			(note("a note", "fact", "  "), "remember needs the `origin`"),
		] {
			assert!(
				says(remember_in(&args, &store).await)
					.await
					.contains(wanted),
				"{wanted}"
			);
		}
		let mut away = note("a note", "fact", "the user");
		away.scope = Some("everywhere".to_string());
		assert!(
			says(remember_in(&away, &store).await)
				.await
				.contains("`everywhere` is not a scope")
		);

		// A note for every workspace reads as one.
		away.scope = Some(" Global ".to_string());
		assert_eq!(
			remember_in(&away, &store).await.unwrap(),
			"remember: saved as #1 (fact · global)\n"
		);
		assert_eq!(store.recent(5).await.unwrap()[0].scope, Scope::Global);
	}

	#[tokio::test]
	async fn with_no_open_file_there_is_nothing_to_recall_and_the_reason_says_so() {
		let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
		reset_for_tests();
		assert!(open_store().is_none());
		assert_eq!(closed_reason(), "the memory file is not open in this run");
		reset_for_tests();
	}
}
