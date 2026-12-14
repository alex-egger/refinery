//! `/sources`: what the tools fetched and kept, and the citation check on a report.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use refinery_base::Result;
use refinery_memory::{
	Checked, Opened, Source, check_citations, counted, date_of, open, take_notice,
};
use refinery_tools::workspace::resolve_workspace_path;
use refinery_tui::cards::{accent, body, dim, err, muted};
use refinery_tui::{
	FrontEnd,
	theme::{ACCENT_ERR, ACCENT_OK, ACCENT_WARN, TEXT_DIM, TEXT_MUTED},
};

/// The most sources `/sources` lists.
const LISTED: usize = 30;
/// How much of a title a list shows.
const SHOWN: usize = 80;

/// `/sources` lists what is kept. `/sources check <file>` checks a report in the workspace: its
/// citations, and its quotations against the sources cited with them.
pub(super) async fn handle_sources_command(tui: &mut dyn FrontEnd, arg: &str) -> Result<()> {
	let store = match open().await {
		Opened::Ready(store) => store,
		Opened::Off(reason) => {
			let _ = take_notice();
			return off(tui, &reason);
		}
	};
	let arg = arg.trim();
	if let Some(file) = arg.strip_prefix("check") {
		let file = file.trim();
		if file.is_empty() {
			return tui.commit_error(
				"`/sources check <file>` takes a report in the workspace, written in Markdown",
			);
		}
		// A file the user named and that cannot be resolved or read is a card, not a crash: an
		// `Err` out of a slash command is fatal to the terminal.
		let path = match resolve_workspace_path(file) {
			Ok(path) => path,
			Err(error) => {
				return tui.commit_error(&format!(
					"'{file}' is not a report this workspace holds ({error})"
				));
			}
		};
		let text = match std::fs::read_to_string(&path) {
			Ok(text) => text,
			Err(error) => return tui.commit_error(&format!("cannot read '{file}': {error}")),
		};
		let found = check_citations(&store, &text).await;
		return commit_check(tui, file, &found);
	}
	if !arg.is_empty() {
		return tui
			.commit_error("`/sources` lists what is kept, or `check <file>` checks a report");
	}
	let sources = store.recent_sources(LISTED).await.map_err(|error| {
		refinery_base::Error::from(format!("the sources could not be listed: {error}"))
	})?;
	let total = store.count().await.unwrap_or(0);
	let mut lines = vec![Line::from(muted(format!(
		"{} · {} kept, {} shown · /sources check <file> checks a report's citations",
		store.path(),
		counted(total, "source"),
		sources.len()
	)))];
	for source in &sources {
		lines.push(source_line(source));
	}
	if sources.is_empty() {
		lines.push(Line::from(dim(
			"none yet; web_fetch keeps what it fetches, and source_search finds it again",
		)));
	}
	tui.commit_system_note("sources", lines)
}

/// The answer to a check: its first line says whether the report holds, and each finding has
/// its line.
fn commit_check(tui: &mut dyn FrontEnd, file: &str, found: &Checked) -> Result<()> {
	let lines: Vec<Line> = found
		.lines()
		.into_iter()
		.enumerate()
		.map(|(at, text)| {
			let color = if at == 0 {
				if found.is_clean() {
					ACCENT_OK
				} else {
					ACCENT_WARN
				}
			} else if text.starts_with("  [S") {
				TEXT_MUTED
			} else if text.starts_with("fetched") {
				TEXT_DIM
			} else {
				ACCENT_ERR
			};
			Line::from(Span::styled(text, Style::default().fg(color)))
		})
		.collect();
	tui.commit_system_note(&format!("sources check · {file}"), lines)
}

/// The file is off for this run, and this is why.
fn off(tui: &mut dyn FrontEnd, reason: &str) -> Result<()> {
	tui.commit_system_note("sources", vec![Line::from(err(reason.to_string()))])
}

/// One source as the list shows it: its number, title, where it came from, when, and its units.
fn source_line(source: &Source) -> Line<'static> {
	let title: String = source.title.chars().take(SHOWN).collect();
	let title = if title.is_empty() {
		source.url.as_str()
	} else {
		title.as_str()
	};
	let when = date_of(&source.fetched_at).unwrap_or("");
	Line::from(vec![
		accent(format!("[S{}] ", source.id)),
		body(title.to_string()),
		muted(format!(
			" ({} · fetched {when} · {})",
			source.origin.name(),
			counted(source.units, "unit")
		)),
	])
}

#[cfg(test)]
mod tests;
