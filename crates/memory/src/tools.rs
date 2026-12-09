//! `recall` and `remember`: the model's side of the notes. The model can save one, change one
//! by its number, and read them. Only the user can remove one.

use refinery_base::tool_impl;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;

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

tool_impl! {
	Recall {
		name: "recall",
		args: RecallArgs,
		description: "Notes saved in earlier sessions that match the words. They may be stale: check before relying on one.",
		parameters: json!({"type":"object","properties":{
					"query":{"type":"string","description":"The words a note should contain"},
					"limit":{"type":"integer","description":"The most notes to return; 5 unless asked, 10 at most"},
					"kind":{"type":"string","enum":["fact","how_to","decision","preference"],"description":"Only notes of this kind"}
				},"required":["query"]}),
		call: args => {
			let store = open_store().ok_or_else(|| ToolExecutionError::other(closed_reason()))?;
					recall_in(&args, &store).await
		},
	}
}

/// The tool's answer for one store, so a test can give its own.
pub async fn recall_in(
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

tool_impl! {
	Remember {
		name: "remember",
		args: RememberArgs,
		description: "Keep a note for later sessions: a decision that was made, how something is done here, a fact the repo does not state, a preference the user expressed.",
		parameters: json!({"type":"object","properties":{
					"text":{"type":"string","description":"The note, in a sentence or two"},
					"kind":{"type":"string","enum":["fact","how_to","decision","preference"],"description":"What it holds"},
					"origin":{"type":"string","description":"Where it was learned: the user, a file, a command"},
					"scope":{"type":"string","enum":["workspace","global"],"description":"workspace for this one (default), global for every one"},
					"id":{"type":"integer","description":"A note's number, to change that note instead"}
				},"required":["text","kind","origin"]}),
		call: args => {
			let store = open_store().ok_or_else(|| ToolExecutionError::other(closed_reason()))?;
					remember_in(&args, &store).await
		},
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
mod tests;
