//! `/resume`: the conversations this workspace saved, and taking one up again.

use ratatui::text::Line;
use refinery_base::{Error, Result};
use refinery_memory::{Listed, Opened, Store, counted, date_of, open};
use refinery_tui::cards::{accent, body, dim, err, muted};
use refinery_tui::{FrontEnd, theme::format_tokens};
use rig::message::{Message, UserContent};

use crate::{
	conversation::{Conversation, mode_of},
	session::SessionState,
	turns::{SessionTurn, turn_index},
	workbench_sync::sync_workbench_sessions,
};

/// The conversations `/resume` lists.
const LISTED: usize = 30;
/// The exchanges drawn of a conversation that is taken up again.
const DRAWN: usize = 6;
/// How much of a title the list shows.
const SHOWN: usize = 80;

/// What `/resume` was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ask<'a> {
	List,
	/// A conversation's number, as the list shows it, or `latest`.
	One(&'a str),
	Forget(&'a str),
}

/// `/resume` lists. `/resume <id>` and `/resume latest` take one up again. `/resume forget <id>`
/// removes one.
pub(super) fn ask(arg: &str) -> Ask<'_> {
	let arg = arg.trim();
	if let Some(rest) = arg.strip_prefix("forget")
		&& (rest.is_empty() || rest.starts_with(char::is_whitespace))
	{
		return Ask::Forget(rest.trim());
	}
	if arg.is_empty() {
		Ask::List
	} else {
		Ask::One(arg)
	}
}

/// Answer `/resume`. The file is read here, and the conversation lands in the tab that is on
/// screen when that tab has said nothing yet, and in a tab of its own otherwise.
pub(super) async fn handle(
	ask: Ask<'_>,
	tui: &mut dyn FrontEnd,
	sessions: &mut Vec<SessionState>,
	turns: &mut Vec<SessionTurn<'_>>,
) -> Result<()> {
	let store = match open().await {
		Opened::Ready(store) => store,
		Opened::Off(reason) => {
			let _ = refinery_memory::take_notice();
			return off(tui, &reason);
		}
	};
	match ask {
		Ask::List => list(&store, tui).await,
		Ask::Forget(arg) => forget(&store, arg, tui, sessions).await,
		Ask::One(arg) => take_up(&store, arg, tui, sessions, turns).await,
	}
}

async fn list(store: &Store, tui: &mut dyn FrontEnd) -> Result<()> {
	let saved = refused(
		store.conversations(LISTED).await,
		"the conversations could not be listed",
	)?;
	let mut lines = vec![Line::from(muted(format!(
		"{} · the conversations this workspace saved, {} shown",
		store.path(),
		saved.len()
	)))];
	for saved in &saved {
		lines.push(line(saved));
	}
	if saved.is_empty() {
		lines.push(Line::from(dim(
			"none yet: a tab's conversation is kept when its first turn ends",
		)));
	}
	lines.push(Line::from(dim(
		"take one up again with /resume <id> or /resume latest; /resume forget <id> removes one",
	)));
	lines.extend(unsaved());
	tui.commit_system_note("resume", lines)
}

async fn forget(
	store: &Store,
	arg: &str,
	tui: &mut dyn FrontEnd,
	sessions: &[SessionState],
) -> Result<()> {
	let Ok(id) = arg.parse::<i64>() else {
		return tui.commit_error(
			"`/resume forget <id>` takes a conversation's number, as `/resume` lists them",
		);
	};
	match store.forget_conversation(id).await {
		Ok(true) => {
			for state in sessions {
				state.conversation.forgotten(id);
			}
			tui.commit_system_note("resume", vec![Line::from(body(format!("forgot #{id}")))])
		}
		Ok(false) => tui.commit_error(&format!("there is no conversation #{id} here")),
		Err(error) => {
			tui.commit_error(&format!("the conversation could not be removed: {error}"))
		}
	}
}

async fn take_up(
	store: &Store,
	arg: &str,
	tui: &mut dyn FrontEnd,
	sessions: &mut Vec<SessionState>,
	turns: &mut Vec<SessionTurn<'_>>,
) -> Result<()> {
	let id = match arg {
		"latest" => {
			let newest = refused(
				store.conversations(1).await,
				"the conversations could not be listed",
			)?;
			let Some(newest) = newest.into_iter().next() else {
				return tui
					.commit_error("no conversation has been saved in this workspace yet");
			};
			newest.id
		}
		_ => {
			let Ok(id) = arg.parse::<i64>() else {
				return tui.commit_error(
					"`/resume` takes a conversation's number, as it lists them, or `latest`",
				);
			};
			id
		}
	};
	let Some(saved) = refused(
		store.conversation(id).await,
		"the conversation could not be read",
	)?
	else {
		return tui.commit_error(&format!(
			"there is no conversation #{id} saved for this workspace"
		));
	};
	let messages: Vec<Message> = serde_json::from_str(&saved.messages).map_err(|_| {
		format!(
			"conversation #{id} could not be read back: it was saved in a form this build does \
			 not know. /resume forget {id} removes it"
		)
	})?;

	// A tab that has said nothing and is running nothing takes the conversation where it is.
	// Any other leaves what it holds alone, and the conversation gets a tab of its own.
	let active = tui.workbench().active_id();
	let on_screen = turn_index(turns, active).is_none()
		&& sessions
			.iter()
			.any(|state| state.id == active && state.messages.is_empty());
	let target = if on_screen {
		tui.workbench_mut().rename(active, &saved.title);
		active
	} else {
		let verbosity = sessions
			.iter()
			.find(|state| state.id == active)
			.map(|state| state.verbosity)
			.unwrap_or_default();
		let Some(id) = tui.workbench_mut().create_tab(Some(saved.title.clone())) else {
			return tui.commit_error(
				"the conversation needs a tab of its own and the tab limit has been reached: \
				 /resume in an empty tab instead",
			);
		};
		sync_workbench_sessions(tui, sessions, verbosity);
		id
	};
	let Some(state) = sessions.iter_mut().find(|state| state.id == target) else {
		return tui.commit_error("the tab for the conversation could not be made");
	};
	state.messages = messages.clone();
	state.title = saved.title.clone();
	state.mode = mode_of(&saved.mode);
	state.session_cost = saved.cost_usd;
	state.session_tokens = saved.tokens.max(0) as u64;
	state.conversation = Conversation::resumed(saved.id, saved.revision);

	tui.set_output_session(target);
	let mut notes = vec![
		Line::from(vec![
			accent("resumed "),
			body(format!(
				"#{} · {} · {}",
				saved.id,
				counted(saved.turns, "turn"),
				format_tokens(saved.tokens.max(0) as u64)
			)),
			muted(format!(
				" · saved {}",
				date_of(&saved.updated_at).unwrap_or(&saved.updated_at)
			)),
		]),
		Line::from(dim(
			"the model has the whole of it; its calls are not drawn again",
		)),
	];
	notes.extend(unsaved());
	tui.commit_system_note("resume", notes)?;
	for exchange in tail(&messages) {
		match exchange {
			Exchange::Prompt(text) => tui.commit_user_prompt(text)?,
			Exchange::Reply(text) => tui.commit_assistant_markdown(text)?,
		}
	}
	Ok(())
}

/// One exchange as the transcript shows it.
#[derive(Debug, PartialEq)]
enum Exchange<'a> {
	Prompt(&'a str),
	Reply(&'a str),
}

/// The last exchanges of a conversation: what the user sent and what the model answered, and
/// none of the calls. A prompt that carries what the model reads and the screen never showed is
/// left out, as it was the first time.
fn tail(messages: &[Message]) -> Vec<Exchange<'_>> {
	let mut shown = Vec::new();
	for message in messages {
		match message {
			Message::User { content } => {
				for part in content {
					if let UserContent::Text(text) = part
						&& !hidden(text.text())
					{
						shown.push(Exchange::Prompt(text.text()));
					}
				}
			}
			Message::Assistant(turn) => {
				for part in &turn.content {
					if let Some(text) = part.as_text()
						&& !text.trim().is_empty()
					{
						shown.push(Exchange::Reply(text));
					}
				}
			}
			Message::System { .. } => {}
		}
	}
	let skip = shown.len().saturating_sub(DRAWN);
	shown.split_off(skip)
}

/// Whether a prompt carries what the model reads and the screen never showed: a mode's
/// paragraph, the notes of earlier sessions, or the `$` runs before a tab's first prompt.
fn hidden(text: &str) -> bool {
	const OPENERS: &[&str] = &[
		"[build mode]",
		"[design mode]",
		"Notes saved in earlier sessions",
		"What earlier runs attempted",
		"Before this prompt I ran these commands",
	];
	OPENERS.iter().any(|opener| text.starts_with(opener))
}

/// A conversation as the list shows it: its number, its first words, and what it took.
fn line(saved: &Listed) -> Line<'static> {
	let mode = if saved.mode.is_empty() {
		"chat"
	} else {
		&saved.mode
	};
	let date = date_of(&saved.updated_at)
		.unwrap_or(&saved.updated_at)
		.to_string();
	Line::from(vec![
		dim(format!("#{} ", saved.id)),
		body(first_line(&saved.title, SHOWN)),
		muted(format!(
			" · {} · {mode} · {} tok · ${:.4} · {date}",
			counted(saved.turns, "turn"),
			format_tokens(saved.tokens.max(0) as u64),
			saved.cost_usd
		)),
	])
}

/// The first line of `text` with its runs of spaces folded, cut to `max` characters.
fn first_line(text: &str, max: usize) -> String {
	let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
	if flat.chars().count() > max {
		let cut: String = flat.chars().take(max.saturating_sub(1)).collect();
		format!("{cut}…")
	} else {
		flat
	}
}

/// The line that says this run saves no conversation, in a run that saves none. What was saved
/// before is still listed, and can still be taken up and forgotten.
fn unsaved() -> Option<Line<'static>> {
	(!refinery_memory::conversations_enabled()).then(|| {
		Line::from(err(
			"no conversation is saved in this run: [memory] conversations = false",
		))
	})
}

/// Memory is off for this run, and this is why.
fn off(tui: &mut dyn FrontEnd, reason: &str) -> Result<()> {
	tui.commit_system_note("resume", vec![Line::from(err(reason.to_string()))])
}

/// Why the file could not answer, said in its own words.
fn refused<T>(outcome: Result<T, sqlx::Error>, what: &str) -> Result<T> {
	outcome.map_err(|error| Error::from(format!("{what}: {error}")))
}

#[cfg(test)]
mod tests;
