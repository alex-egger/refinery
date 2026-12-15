//! `/models`: the models this machine can run, which of them are here, and putting one on or
//! taking one off.
//!
//! A bare `/models` is the list, one line a model. `install <id>` chooses the model and starts
//! the download as a background job, the way `/audit` starts its run: the job's line says how it
//! ended, and the deck over the input box says how far the bytes have come while it runs.
//! `use <id>` names the chat model that answers, and takes effect at the next start: this
//! session's server was started with the one it runs on. `remove <id>` takes one off, and the
//! chat model the session runs on stays. The decisions are kept in pure functions that take the
//! catalog and the facts as arguments, so the tests never touch the cache on this machine.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::swarm_jobs::{job_sink, swarm_job_future, track_job_handle};
use refinery_base::{Result, dotenv::Provider};
use refinery_models::models;
use refinery_tools::{
	session::{SessionScope, spawn_with_session_scope},
	workspace::current_interactive_session,
};
use refinery_tui::cards::{body, dim};
use refinery_tui::{
	FrontEnd,
	theme::{ACCENT_OK, TEXT_DIM},
};

use super::parsing::SlashOutcome;

/// `/models` on its own is the list; `install`, `use` and `remove` take an id; anything else is
/// the usage, the way `/mcp` gives its own.
pub(super) async fn handle_models_command(
	tui: &mut dyn FrontEnd,
	arg: &str,
	provider: Provider,
) -> Result<SlashOutcome> {
	let arg = arg.trim();
	let (action, id) = match arg.split_once(char::is_whitespace) {
		Some((action, rest)) => (action, rest.trim()),
		None => (arg, ""),
	};
	match action {
		"" => {
			let rows = facts();
			tui.commit_system_note(
				"models on this machine",
				list_lines(&rows, models::answering()),
			)?;
			Ok(SlashOutcome::Continue)
		}
		"install" => install(tui, id).await,
		"use" => use_model(tui, id).await,
		"remove" => remove(tui, id, provider),
		_ => {
			tui.commit_error(&usage())?;
			Ok(SlashOutcome::Continue)
		}
	}
}

/// What is on this machine, model by model, in catalog order: whether it is here whole, and how
/// many bytes of it are still to fetch. This one reads the cache; the tests hand their own facts
/// to [`list_lines`].
fn facts() -> Vec<(&'static models::Model, bool, u64)> {
	models::MODELS
		.iter()
		.map(|model| match models::dir(model) {
			Some(dir) => (
				model,
				models::installed(model),
				models::outstanding_in(&dir, model),
			),
			None => (model, false, model.bytes()),
		})
		.collect()
}

/// The list's lines from the facts gathered elsewhere: whether each model is here, and how many
/// bytes of it are still to fetch. The chat model that answers is marked. The last line is what
/// one does about it.
fn list_lines(
	rows: &[(&'static models::Model, bool, u64)],
	answering: &'static models::Model,
) -> Vec<Line<'static>> {
	let mut lines: Vec<Line<'static>> = rows
		.iter()
		.map(|(model, here, outstanding)| {
			list_row(model, *here, *outstanding, model.id == answering.id)
		})
		.collect();
	lines.push(Line::from(dim(
		"/models install <id> · /models remove <id> · /models use <id>",
	)));
	lines
}

/// One row of the list: the mark, the model as it is named on screen, and where it stands. A
/// model that is here is lit; one whose bytes have begun to come down says how far they got; the
/// chat model that answers is marked.
fn list_row(
	model: &'static models::Model,
	here: bool,
	outstanding: u64,
	answers: bool,
) -> Line<'static> {
	let (glyph, colour) = if here {
		("● ", ACCENT_OK)
	} else {
		("○ ", TEXT_DIM)
	};
	let stands = if here {
		format!(
			"{} · {} · {}",
			model.id,
			models::size(model.bytes()),
			model.blurb
		)
	} else if outstanding < model.bytes() {
		format!(
			"{} · {} of {} came down · {}",
			model.id,
			models::size(model.bytes() - outstanding),
			models::size(model.bytes()),
			model.blurb
		)
	} else {
		format!(
			"{} · {} · {}",
			model.id,
			models::size(model.bytes()),
			model.blurb
		)
	};
	let marker = if answers { "▸ " } else { "  " };
	Line::from(vec![
		Span::styled(format!("{marker}{glyph}"), Style::default().fg(colour)),
		body(model.title.to_string()),
		dim(format!("  {stands}")),
	])
}

/// Why a model may not be taken off, if it may not be. `served` is the chat model this session's
/// server was started with: with no key that is what the session talks through, so the answer
/// names the way out. Any other chat model may be taken off, whichever one answers next.
fn removal_refusal(
	model: &models::Model,
	provider: Provider,
	served: Option<&'static models::Model>,
) -> Option<String> {
	match model.kind {
		models::Kind::Chat if provider == Provider::Local && served == Some(model) => {
			Some(format!(
				"{} is what this session runs on: start refinery with an API key to take it off",
				model.title
			))
		}
		_ => None,
	}
}

/// The error for an id the catalog has not, with the ids there are.
fn unknown_model(id: &str) -> String {
	format!(
		"'{id}' is not a model on this machine: the models are {}",
		models::MODELS
			.iter()
			.map(|model| model.id)
			.collect::<Vec<_>>()
			.join(" · ")
	)
}

/// The error for an id that is not one of the chat models, with the ids that are. An id the
/// catalog has not is the same error as anywhere else.
fn not_a_chat_model(id: &str) -> String {
	if models::find(id).is_none() {
		return unknown_model(id);
	}
	format!(
		"'{id}' is not a chat model: the ones that answer are {}",
		models::chats()
			.map(|model| model.id)
			.collect::<Vec<_>>()
			.join(" · ")
	)
}

/// The usage, as one line.
fn usage() -> String {
	"usage: /models | /models install <id> | /models use <id> | /models remove <id>"
		.to_string()
}

/// The line the fetch commits as it starts: what it will bring, and where the progress is read.
fn fetching_lines(model: &models::Model) -> Vec<Line<'static>> {
	let files = model.files.len();
	vec![Line::from(dim(format!(
		"{} in {} {} · the line over the input box says how far it has got",
		models::size(model.bytes()),
		files,
		if files == 1 { "file" } else { "files" }
	)))]
}

/// `install <id>`: choose the model, so it is fetched again without asking if it is ever
/// missing, and start the download as a background job.
async fn install(tui: &mut dyn FrontEnd, id: &str) -> Result<SlashOutcome> {
	let Some(model) = models::find(id) else {
		tui.commit_error(&unknown_model(id))?;
		return Ok(SlashOutcome::Continue);
	};
	if models::installed(model) {
		tui.commit_system_note(
			"models",
			vec![Line::from(body(format!("{} is here already", model.title)))],
		)?;
		return Ok(SlashOutcome::Continue);
	}
	fetch_job(tui, model).await
}

/// `use <id>`: name the chat model that answers. This session's server was started with the one
/// it runs on, so the switch takes effect at the next start; a model that is not here yet is
/// fetched now, as `install` fetches one.
async fn use_model(tui: &mut dyn FrontEnd, id: &str) -> Result<SlashOutcome> {
	let Some(model) = models::find_chat(id) else {
		tui.commit_error(&not_a_chat_model(id))?;
		return Ok(SlashOutcome::Continue);
	};
	models::answer_with(model)?;
	let mut lines = vec![Line::from(body(format!(
		"{} answers from the next start",
		model.title
	)))];
	if let Some(serving) = models::served()
		&& serving.id != model.id
	{
		lines.push(Line::from(dim(format!(
			"this session still runs on {}",
			serving.title
		))));
	}
	tui.commit_system_note("models", lines)?;
	if models::installed(model) {
		return Ok(SlashOutcome::Continue);
	}
	fetch_job(tui, model).await
}

/// The download of `model` as a background job, the way `/audit` starts its run. One download
/// runs at a time.
async fn fetch_job(
	tui: &mut dyn FrontEnd,
	model: &'static models::Model,
) -> Result<SlashOutcome> {
	if let Some(progress) = models::downloading() {
		tui.commit_error(&format!(
			"{} is coming down already: {} · {} of {}",
			progress.model.id,
			progress.file.at,
			models::size(progress.done),
			models::size(progress.total),
		))?;
		return Ok(SlashOutcome::Continue);
	}
	let Some((session, tx)) = job_sink() else {
		tui.commit_error(
			"no job sink is open for this tab, so the download has nowhere to report; start \
			 it again from the session itself",
		)?;
		return Ok(SlashOutcome::Continue);
	};
	models::want(model, true)?;
	tui.commit_system_note(&format!("fetching {}", model.id), fetching_lines(model))?;
	let interactive_session = current_interactive_session();
	let scope = SessionScope::capture();
	let title = format!("fetching {}", model.id);
	let run = swarm_job_future(
		title,
		models::fetch(model),
		session,
		interactive_session,
		tx,
	);
	let handle = spawn_with_session_scope(scope, run);
	track_job_handle(handle, interactive_session);
	Ok(SlashOutcome::Continue)
}

/// `remove <id>`: unchoose the model and take its directory off this machine, whole or half
/// come down.
fn remove(tui: &mut dyn FrontEnd, id: &str, provider: Provider) -> Result<SlashOutcome> {
	let Some(model) = models::find(id) else {
		tui.commit_error(&unknown_model(id))?;
		return Ok(SlashOutcome::Continue);
	};
	if let Some(refusal) = removal_refusal(model, provider, models::served()) {
		tui.commit_error(&refusal)?;
		return Ok(SlashOutcome::Continue);
	}
	let was_here = models::installed(model);
	models::want(model, false)?;
	models::remove(model)?;
	let said = if was_here {
		format!("{} is gone", model.title)
	} else {
		format!(
			"{} was not on this machine, and stays unchosen",
			model.title
		)
	};
	tui.commit_system_note("models", vec![Line::from(body(said))])?;
	// What the model is offered follows on its own: the loop looks at the models as it comes round.
	Ok(SlashOutcome::Continue)
}

#[cfg(test)]
mod tests;
