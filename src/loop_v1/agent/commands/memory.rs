//! `/memory`, `/usage`, and the notes that go in front of a tab's first prompt.

use std::sync::atomic::{AtomicBool, Ordering};

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::{
	Result,
	loop_v1::{
		memory::{Note, Opened, Store, counted, date_of, open, preamble, take_notice, times},
		tools::workspace::current_interactive_session,
		tui::{
			InlineTui,
			theme::{ACCENT_ERR, BRAND_CYAN, TEXT_BODY, TEXT_DIM, TEXT_MUTED, format_tokens},
		},
	},
};

/// The most notes `/memory` lists.
const LISTED: usize = 50;
/// How much of one note a list shows.
const SHOWN: usize = 160;
/// The notes that go in front of a first prompt.
const FIRST_PROMPT: usize = 3;

/// Whether this run has said where its memory file is. It says so once.
static WHERE_SAID: AtomicBool = AtomicBool::new(false);

/// A tab's first prompt goes to the model with the notes earlier sessions left that match it.
/// On screen: where the file is, the first time, and what was found.
pub(in crate::loop_v1::agent) async fn first_prompt_notes(
	input: &str,
	tui: &mut InlineTui,
) -> Result<String> {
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
	let mut lines: Vec<Line> = Vec::new();
	if !WHERE_SAID.swap(true, Ordering::Relaxed) {
		lines.push(Line::from(Span::styled(
			format!(
				"{} · {} for this workspace and everywhere · /memory lists them, /usage \
				 shows what this run has spent",
				store.path(),
				counted(notes_count(store.as_ref()).await, "note")
			),
			Style::default().fg(TEXT_MUTED),
		)));
	}
	if notes.is_empty() {
		if !lines.is_empty() {
			tui.commit_system_note("memory", lines)?;
		}
		return Ok(String::new());
	}
	lines.push(Line::from(Span::styled(
		"notes from earlier sessions go with this prompt; they may be stale",
		Style::default().fg(TEXT_DIM),
	)));
	for note in &notes {
		lines.push(note_line(note));
	}
	tui.commit_system_note("memory", lines)?;
	Ok(preamble(&notes))
}

/// How many notes this workspace can see.
/// How many notes this workspace can see.
async fn notes_count(store: &Store) -> i64 {
	store
		.by_kind()
		.await
		.map(|kinds| kinds.iter().map(|kind| kind.count).sum())
		.unwrap_or(0)
}

/// `/memory` lists the notes. `/memory forget <id>` removes one.
pub(super) async fn handle_memory_command(tui: &mut InlineTui, arg: &str) -> Result<()> {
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
			Ok(true) => tui.commit_system_note(
				"memory",
				vec![Line::from(Span::styled(
					format!("forgot #{id}"),
					Style::default().fg(TEXT_BODY),
				))],
			),
			Ok(false) => tui.commit_error(&format!("there is no note #{id} here")),
			Err(error) => tui.commit_error(&format!("the note could not be removed: {error}")),
		};
	}
	if !arg.is_empty() {
		return tui.commit_error("`/memory` lists the notes, or `forget <id>` removes one");
	}
	let notes = store.recent(LISTED).await.map_err(|error| {
		crate::AnyError::from(format!("the notes could not be listed: {error}"))
	})?;
	let mut lines = vec![Line::from(Span::styled(
		format!(
			"{} · {} for this workspace and everywhere, {} shown",
			store.path(),
			counted(notes_count(store.as_ref()).await, "note"),
			notes.len()
		),
		Style::default().fg(TEXT_MUTED),
	))];
	for note in &notes {
		lines.push(note_line(note));
	}
	if notes.is_empty() {
		lines.push(Line::from(Span::styled(
			"none yet; the model saves one with `remember` when it is asked, or when a decision \
				 is worth keeping",
			Style::default().fg(TEXT_DIM),
		)));
	}
	lines.push(Line::from(Span::styled(
		"remove one with /memory forget <id>",
		Style::default().fg(TEXT_DIM),
	)));
	tui.commit_system_note("memory", lines)
}

/// `/usage`: what this run's model calls took, how its tool calls ended, and what was refused.
pub(super) async fn handle_usage_command(tui: &mut InlineTui) -> Result<()> {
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
			crate::AnyError::from(format!("the ledger could not be read: {error}"))
		})?;
	let usage = store.usage(session).await.map_err(|error| {
		crate::AnyError::from(format!("the ledger could not be read: {error}"))
	})?;
	let mut lines: Vec<Line> = Vec::new();
	if usage.spent.is_empty() && usage.ran.is_empty() {
		lines.push(Line::from(Span::styled(
			"nothing recorded for this tab yet",
			Style::default().fg(TEXT_MUTED),
		)));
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
			Span::styled(
				format!("{:<14} ", spent.agent),
				Style::default().fg(BRAND_CYAN),
			),
			Span::styled(
				format!("{:<24} ", spent.model),
				Style::default().fg(TEXT_DIM),
			),
			Span::styled(text, Style::default().fg(TEXT_BODY)),
			Span::styled(
				format!("   ${:.4}", spent.cost),
				Style::default().fg(TEXT_BODY),
			),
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
			Span::styled(
				format!("{:<14} ", ran.agent),
				Style::default().fg(BRAND_CYAN),
			),
			Span::styled(text, Style::default().fg(TEXT_BODY)),
		]));
	}
	if !usage.refused.is_empty() {
		let refused: Vec<String> = usage
			.refused
			.iter()
			.map(|refused| format!("{} ×{}", refused.tool, refused.count))
			.collect();
		lines.push(Line::from(Span::styled(
			format!("refused: {}", refused.join(" · ")),
			Style::default().fg(TEXT_DIM),
		)));
	}
	if let Ok(all) = store.lifetime().await {
		lines.push(Line::from(Span::styled(
			format!(
				"every run in this file: {} with model calls · {} · ${:.4} · {}, {} refused",
				counted(all.sessions, "session"),
				counted(all.calls, "call"),
				all.cost,
				counted(all.tools.max(0), "tool call"),
				all.denied
			),
			Style::default().fg(TEXT_MUTED),
		)));
	}
	tui.commit_system_note("usage", lines)
}

/// Memory is off for this run, and this is why.
fn off(tui: &mut InlineTui, reason: &str) -> Result<()> {
	tui.commit_system_note(
		"memory",
		vec![Line::from(Span::styled(
			reason.to_string(),
			Style::default().fg(ACCENT_ERR),
		))],
	)
}

/// One note as the lists show it: its number, what it holds, its first words, where it came from.
fn note_line(note: &Note) -> Line<'static> {
	let saved = date_of(&note.updated_at).map_or_else(String::new, |date| format!(", {date}"));
	Line::from(vec![
		Span::styled(format!("#{} ", note.id), Style::default().fg(TEXT_DIM)),
		Span::styled(
			format!("[{} · {}] ", note.kind.name(), note.scope.name()),
			Style::default().fg(BRAND_CYAN),
		),
		Span::styled(
			first_line(&note.text, SHOWN),
			Style::default().fg(TEXT_BODY),
		),
		Span::styled(
			format!(" ({}{saved})", note.origin),
			Style::default().fg(TEXT_MUTED),
		),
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
mod tests {
	use super::*;
	use crate::loop_v1::memory::{Kind, Scope};

	fn note(text: &str) -> Note {
		Note {
			id: 12,
			scope: Scope::Workspace,
			kind: Kind::Decision,
			text: text.to_string(),
			origin: "the user said".to_string(),
			updated_at: "2026-12-04T18:03:11Z".to_string(),
			recalled: 3,
		}
	}

	#[test]
	fn a_note_is_shown_by_its_first_line_cut_short() {
		assert_eq!(
			first_line("  the ledger   lives\nin one file  ", 40),
			"the ledger lives"
		);
		assert_eq!(first_line("   ", 10), "");
		let long = "x".repeat(SHOWN + 20);
		let cut = first_line(&long, SHOWN);
		assert_eq!(cut.chars().count(), SHOWN);
		assert!(cut.ends_with('…'));
	}

	#[test]
	fn a_note_line_names_its_number_kind_words_and_origin() {
		let line = note_line(&note("deploys go out on Tuesdays")).to_string();
		assert_eq!(
			line,
			"#12 [decision · workspace] deploys go out on Tuesdays (the user said, 2026-12-04)"
		);
	}
}
