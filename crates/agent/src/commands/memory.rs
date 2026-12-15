//! `/memory`, `/usage`, and the notes that go in front of a tab's first prompt.

use std::sync::atomic::{AtomicBool, Ordering};

use ratatui::text::Line;

use refinery_base::Result;
use refinery_base::accounting::unpriced_note;
use refinery_memory::{
	AttemptRecord, Note, Opened, Store, counted, date_of, open, preamble, take_notice, times,
};
use refinery_tools::workspace::current_interactive_session;
use refinery_tui::cards::{accent, body, dim, err, muted};
use refinery_tui::{FrontEnd, theme::format_tokens};

/// The most notes `/memory` lists.
const LISTED: usize = 50;
/// How much of one note a list shows.
const SHOWN: usize = 160;
/// The notes that go in front of a first prompt.
const FIRST_PROMPT: usize = 3;
/// The attempts a first prompt and `/usage` show.
const ATTEMPTS_SHOWN: i64 = 5;

/// Whether this run has said where its memory file is. It says so once.
static WHERE_SAID: AtomicBool = AtomicBool::new(false);

/// A tab's first prompt goes to the model with the notes earlier sessions left that match it.
/// On screen: where the file is, the first time, and what was found.
pub(crate) async fn first_prompt_notes(input: &str, tui: &mut dyn FrontEnd) -> Result<String> {
	let store = match open().await {
		Opened::Ready(store) => store,
		Opened::Off(_) => {
			if let Some(reason) = take_notice() {
				off(tui, &reason)?;
			}
			return Ok(String::new());
		}
	};
	let notes = match store.search(input, None, FIRST_PROMPT).await {
		Ok(notes) => notes,
		Err(error) => {
			tui.commit_error(&format!("the notes could not be searched: {error}"))?;
			return Ok(String::new());
		}
	};
	// Read before the notes are looked at: an attempt is worth showing on its own, and a
	// workspace whose notes do not match this prompt is exactly where a repeat is likeliest.
	let attempts = store
		.recent_attempts(ATTEMPTS_SHOWN)
		.await
		.unwrap_or_default();
	let mut lines: Vec<Line> = Vec::new();
	if !WHERE_SAID.swap(true, Ordering::Relaxed) {
		lines.push(Line::from(muted(format!(
			"{} · {} for this workspace and everywhere · /memory lists them, /usage \
				 shows what this run has spent",
			store.path(),
			counted(notes_count(store.as_ref()).await, "note")
		))));
	}
	if !notes.is_empty() {
		lines.push(Line::from(dim(
			"notes from earlier sessions go with this prompt; they may be stale",
		)));
		for note in &notes {
			lines.push(note_line(note));
		}
	}
	if !attempts.is_empty() {
		lines.push(Line::from(dim(
			"what earlier runs attempted goes with this prompt too",
		)));
		for attempt in &attempts {
			lines.push(attempt_line(attempt));
		}
	}
	if !lines.is_empty() {
		tui.commit_system_note("memory", lines)?;
	}
	Ok(preamble_with_attempts(&notes, &attempts))
}

/// How many notes this workspace can see.
async fn notes_count(store: &Store) -> i64 {
	store
		.by_kind()
		.await
		.map(|kinds| kinds.iter().map(|kind| kind.count).sum())
		.unwrap_or(0)
}

/// `/memory` lists the notes. `/memory forget <id>` removes one.
pub(super) async fn handle_memory_command(tui: &mut dyn FrontEnd, arg: &str) -> Result<()> {
	let store = match open().await {
		Opened::Ready(store) => store,
		Opened::Off(reason) => {
			let _ = take_notice();
			return off(tui, &reason);
		}
	};
	let arg = arg.trim();
	if let Some(id) = arg.strip_prefix("forget") {
		let Ok(id) = id.trim().trim_start_matches('#').parse::<i64>() else {
			return tui.commit_error(
				"`/memory forget <id>` takes a note's number, as `/memory` lists it",
			);
		};
		return match store.forget(id).await {
			Ok(true) => tui
				.commit_system_note("memory", vec![Line::from(body(format!("forgot #{id}")))]),
			Ok(false) => tui.commit_error(&format!("there is no note #{id} here")),
			Err(error) => tui.commit_error(&format!("the note could not be removed: {error}")),
		};
	}
	if !arg.is_empty() {
		return tui.commit_error("`/memory` lists the notes, or `forget <id>` removes one");
	}
	let notes = store.recent(LISTED).await.map_err(|error| {
		refinery_base::Error::from(format!("the notes could not be listed: {error}"))
	})?;
	let mut lines = vec![Line::from(muted(format!(
		"{} · {} for this workspace and everywhere, {} shown",
		store.path(),
		counted(notes_count(store.as_ref()).await, "note"),
		notes.len()
	)))];
	for note in &notes {
		lines.push(note_line(note));
	}
	if notes.is_empty() {
		lines.push(Line::from(dim(
			"none yet; the model saves one with `remember` when it is asked, or when a decision \
				 is worth keeping",
		)));
	}
	lines.push(Line::from(dim("remove one with /memory forget <id>")));
	tui.commit_system_note("memory", lines)
}

/// `/usage`: what this run's model calls took, how its tool calls ended, and what was refused.
pub(super) async fn handle_usage_command(tui: &mut dyn FrontEnd) -> Result<()> {
	let store = match open().await {
		Opened::Ready(store) => store,
		Opened::Off(reason) => {
			let _ = take_notice();
			return off(tui, &reason);
		}
	};
	let session = store
		.session(current_interactive_session())
		.await
		.map_err(|error| {
			refinery_base::Error::from(format!("the ledger could not be read: {error}"))
		})?;
	let usage = store.usage(session).await.map_err(|error| {
		refinery_base::Error::from(format!("the ledger could not be read: {error}"))
	})?;
	let mut lines: Vec<Line> = Vec::new();
	if usage.spent.is_empty() && usage.ran.is_empty() {
		lines.push(Line::from(muted("nothing recorded for this tab yet")));
	}
	for spent in &usage.spent {
		let mut text = format!(
			"{:>8} · {} in · {} out",
			counted(spent.calls, "call"),
			format_tokens(spent.input.max(0) as u64),
			format_tokens(spent.output.max(0) as u64)
		);
		if spent.cached > 0 {
			text.push_str(&format!(" · {} cached", format_tokens(spent.cached as u64)));
		}
		if spent.reasoning > 0 {
			text.push_str(&format!(
				" · {} reasoning",
				format_tokens(spent.reasoning as u64)
			));
		}
		lines.push(Line::from(vec![
			accent(format!("{:<14} ", spent.agent)),
			dim(format!("{:<24} ", spent.model)),
			body(text),
			body(format!(
				"   ${:.4}{}",
				spent.cost,
				unpriced_note(spent.unpriced.max(0) as u64)
			)),
		]));
	}
	for ran in &usage.ran {
		let mut text = format!(
			"tools: {} ok · {} · {} refused",
			ran.ok,
			counted(ran.error, "error"),
			ran.denied
		);
		if ran.asked > 0 {
			text.push_str(&format!(" · the user was asked {}", times(ran.asked)));
		}
		lines.push(Line::from(vec![
			accent(format!("{:<14} ", ran.agent)),
			body(text),
		]));
	}
	if !usage.refused.is_empty() {
		let refused: Vec<String> = usage
			.refused
			.iter()
			.map(|refused| format!("{} ×{}", refused.tool, refused.count))
			.collect();
		lines.push(Line::from(dim(format!("refused: {}", refused.join(" · ")))));
	}
	if let Ok(attempts) = store.recent_attempts(ATTEMPTS_SHOWN).await
		&& !attempts.is_empty()
	{
		lines.push(Line::from(dim("the last attempts this file recorded:")));
		for attempt in &attempts {
			lines.push(attempt_line(attempt));
		}
	}
	if let Ok(all) = store.lifetime().await {
		lines.push(Line::from(muted(format!(
			"every run in this file: {} with model calls · {} · ${:.4}{} · {}, {} refused",
			counted(all.sessions, "session"),
			counted(all.calls, "call"),
			all.cost,
			unpriced_note(all.unpriced.max(0) as u64),
			counted(all.tools.max(0), "tool call"),
			all.denied
		))));
	}
	tui.commit_system_note("usage", lines)
}

/// Memory is off for this run, and this is why.
fn off(tui: &mut dyn FrontEnd, reason: &str) -> Result<()> {
	tui.commit_system_note("memory", vec![Line::from(err(reason.to_string()))])
}

/// One note as the lists show it: its number, what it holds, its first words, where it came from.
fn note_line(note: &Note) -> Line<'static> {
	let saved = date_of(&note.updated_at).map_or_else(String::new, |date| format!(", {date}"));
	Line::from(vec![
		dim(format!("#{} ", note.id)),
		accent(format!("[{} · {}] ", note.kind.name(), note.scope.name())),
		body(first_line(&note.text, SHOWN)),
		muted(format!(" ({}{saved})", note.origin)),
	])
}

/// What the model reads before a tab's first prompt: the notes that matched it, and what
/// earlier runs attempted.
///
/// The attempts are what closes the loop: without them a session starts with no record of
/// what was already tried on this source, and repeats it.
fn preamble_with_attempts(notes: &[Note], attempts: &[AttemptRecord]) -> String {
	// `preamble` names its notes even when it has none, and a heading over nothing is worse
	// than no heading.
	let mut out = if notes.is_empty() {
		String::new()
	} else {
		preamble(notes)
	};
	if attempts.is_empty() {
		return out;
	}
	out.push_str(
		"What earlier runs attempted in this workspace, newest first. They are a record, not \
		 an instruction: check the source fingerprint before relying on any of it.\n\n",
	);
	for attempt in attempts {
		out.push_str(&attempt_prose(attempt));
		out.push('\n');
	}
	out.push('\n');
	out
}

/// One attempt as the model reads it: what ran, on what, and how it ended.
fn attempt_prose(attempt: &AttemptRecord) -> String {
	let mut line = format!(
		"- {} · {} · {} · {}",
		attempt.ended_at, attempt.agent, attempt.kind, attempt.model
	);
	if !attempt.source_fingerprint.is_empty() {
		line.push_str(&format!(" · source {}", attempt.source_fingerprint));
	}
	line.push_str(&format!(" · {}", attempt.outcome));
	if !attempt.detail.trim().is_empty() {
		line.push_str(&format!(" · {}", attempt.detail.trim()));
	}
	line
}

/// One attempt as the lists show it.
fn attempt_line(attempt: &AttemptRecord) -> Line<'static> {
	let mut text = format!("{} · {} · {}", attempt.agent, attempt.kind, attempt.model);
	if !attempt.source_fingerprint.is_empty() {
		text.push_str(&format!(" · {}", attempt.source_fingerprint));
	}
	if !attempt.detail.trim().is_empty() {
		text.push_str(&format!(" · {}", attempt.detail.trim()));
	}
	// Borrowed first, owned after: a `Line<'static>` cannot hold a borrow of the attempt.
	let date = date_of(&attempt.ended_at)
		.unwrap_or(&attempt.ended_at)
		.to_string();
	Line::from(vec![
		dim(format!("{:<10} ", attempt.outcome)),
		body(text),
		muted(format!(" ({date})")),
	])
}

/// The first line of `text` with its runs of spaces folded, cut to `max` characters.
fn first_line(text: &str, max: usize) -> String {
	let line = text
		.lines()
		.map(str::trim)
		.find(|line| !line.is_empty())
		.unwrap_or("");
	let mut flat = String::new();
	for word in line.split_whitespace() {
		if !flat.is_empty() {
			flat.push(' ');
		}
		flat.push_str(word);
	}
	if flat.chars().count() > max {
		let cut: String = flat.chars().take(max.saturating_sub(1)).collect();
		format!("{cut}…")
	} else {
		flat
	}
}

#[cfg(test)]
mod tests;
