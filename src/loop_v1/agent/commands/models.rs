//! `/models`: the models this machine can run, which of them are here, and putting one on or
//! taking one off.
//!
//! A bare `/models` is the list, one line a model. `install <id>` chooses the model and starts
//! the download as a background job, the way `/audit` starts its run: the job's line says how it
//! ended, and the deck over the input box says how far the bytes have come while it runs.
//! `remove <id>` takes one off, and the chat model stays while the session runs on it. The
//! decisions are kept in pure functions that take the catalog and the facts as arguments, so the
//! tests never touch the cache on this machine.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::{
	Result,
	loop_v1::{
		agent::swarm_jobs::{job_sink, swarm_job_future, track_job_handle},
		dotenv::Provider,
		models,
		session::{SessionScope, spawn_with_session_scope},
		tools::workspace::current_interactive_session,
		tui::{
			InlineTui,
			theme::{ACCENT_OK, TEXT_BODY, TEXT_DIM},
		},
	},
};

use super::parsing::SlashOutcome;

/// `/models` on its own is the list; `install` and `remove` take an id; anything else is the
/// usage, the way `/mcp` gives its own.
pub(super) async fn handle_models_command(
	tui: &mut InlineTui,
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
			tui.commit_system_note("models on this machine", list_lines(&rows))?;
			Ok(SlashOutcome::Continue)
		}
		"install" => install(tui, id).await,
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
/// bytes of it are still to fetch. The last line is what one does about it.
fn list_lines(rows: &[(&'static models::Model, bool, u64)]) -> Vec<Line<'static>> {
	let mut lines: Vec<Line<'static>> = rows
		.iter()
		.map(|(model, here, outstanding)| list_row(model, *here, *outstanding))
		.collect();
	lines.push(Line::from(Span::styled(
		"/models install <id> · /models remove <id>",
		Style::default().fg(TEXT_DIM),
	)));
	lines
}

/// One row of the list: the mark, the model as it is named on screen, and where it stands. A
/// model that is here is lit; one whose bytes have begun to come down says how far they got.
fn list_row(model: &models::Model, here: bool, outstanding: u64) -> Line<'static> {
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
	Line::from(vec![
		Span::styled(glyph.to_string(), Style::default().fg(colour)),
		Span::styled(model.title.to_string(), Style::default().fg(TEXT_BODY)),
		Span::styled(format!("  {stands}"), Style::default().fg(TEXT_DIM)),
	])
}

/// Why a model may not be taken off, if it may not be. The chat model is what the session talks
/// through while there is no key, so with the run on it the answer names the way out.
fn removal_refusal(model: &models::Model, provider: Provider) -> Option<String> {
	match model.kind {
		models::Kind::Chat if provider == Provider::Local => Some(format!(
			"{} is what this session runs on: start refinery with an API key to take it off",
			model.title
		)),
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

/// The usage, as one line.
fn usage() -> String {
	"usage: /models | /models install <id> | /models remove <id>".to_string()
}

/// The line the fetch commits as it starts: what it will bring, and where the progress is read.
fn fetching_lines(model: &models::Model) -> Vec<Line<'static>> {
	let files = model.files.len();
	vec![Line::from(Span::styled(
		format!(
			"{} in {} {} · the line over the input box says how far it has got",
			models::size(model.bytes()),
			files,
			if files == 1 { "file" } else { "files" }
		),
		Style::default().fg(TEXT_DIM),
	))]
}

/// `install <id>`: choose the model, so it is fetched again without asking if it is ever
/// missing, and start the download as a background job. One download runs at a time.
async fn install(tui: &mut InlineTui, id: &str) -> Result<SlashOutcome> {
	let Some(model) = models::find(id) else {
		tui.commit_error(&unknown_model(id))?;
		return Ok(SlashOutcome::Continue);
	};
	if models::installed(model) {
		tui.commit_system_note(
			"models",
			vec![Line::from(Span::styled(
				format!("{} is here already", model.title),
				Style::default().fg(TEXT_BODY),
			))],
		)?;
		return Ok(SlashOutcome::Continue);
	}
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
fn remove(tui: &mut InlineTui, id: &str, provider: Provider) -> Result<SlashOutcome> {
	let Some(model) = models::find(id) else {
		tui.commit_error(&unknown_model(id))?;
		return Ok(SlashOutcome::Continue);
	};
	if let Some(refusal) = removal_refusal(model, provider) {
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
	tui.commit_system_note(
		"models",
		vec![Line::from(Span::styled(
			said,
			Style::default().fg(TEXT_BODY),
		))],
	)?;
	// What the model is offered follows on its own: the loop looks at the models as it comes round.
	Ok(SlashOutcome::Continue)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_list_names_every_model_and_where_it_stands() {
		let chat = models::by(models::Kind::Chat);
		let vision = models::by(models::Kind::Vision);
		let draw = models::by(models::Kind::Draw);
		let rows = vec![
			(chat, true, 0),
			(vision, false, vision.bytes() - 412_000_000),
			(draw, false, draw.bytes()),
		];
		let lines = list_lines(&rows);
		assert_eq!(lines.len(), 4, "a model a line, and the line of what to do");
		assert_eq!(
			lines[0].to_string(),
			"● LFM2.5-1.2B-Instruct  lfm2.5-1.2b-instruct · 731 MB · answers with no key"
		);
		assert_eq!(
			lines[1].to_string(),
			"○ LFM2.5-VL-450M  lfm2.5-vl-450m · 412 MB of 902 MB came down · reads pictures"
		);
		assert_eq!(
			lines[2].to_string(),
			"○ SD-Turbo  sd-turbo · 2.6 GB · draws pictures"
		);
		assert_eq!(
			lines[3].to_string(),
			"/models install <id> · /models remove <id>"
		);
	}

	#[test]
	fn the_chat_model_stays_while_the_session_runs_on_it() {
		let chat = models::by(models::Kind::Chat);
		let vision = models::by(models::Kind::Vision);
		let refusal = removal_refusal(chat, Provider::Local).expect("the chat model is kept");
		assert!(refusal.contains("with an API key"), "{refusal}");
		assert!(removal_refusal(chat, Provider::Compatible).is_none());
		assert!(removal_refusal(chat, Provider::Anthropic).is_none());
		assert!(removal_refusal(vision, Provider::Local).is_none());
	}

	#[test]
	fn an_unknown_id_lists_the_ids_there_are() {
		let said = unknown_model("sd2");
		assert!(said.contains("'sd2'"), "{said}");
		assert!(said.contains("lfm2.5-1.2b-instruct"), "{said}");
		assert!(said.contains("lfm2.5-vl-450m"), "{said}");
		assert!(said.contains("sd-turbo"), "{said}");
	}

	#[test]
	fn the_fetch_note_says_what_it_will_bring_and_where_progress_is_read() {
		let vision = models::by(models::Kind::Vision);
		let said = fetching_lines(vision)[0].to_string();
		assert!(said.contains("902 MB"), "{said}");
		assert!(said.contains("in 7 files"), "{said}");
		assert!(said.contains("the line over the input box"), "{said}");
		let chat = models::by(models::Kind::Chat);
		assert!(
			fetching_lines(chat)[0].to_string().contains("in 1 file"),
			"{said}"
		);
	}

	#[test]
	fn the_usage_names_all_three_shapes() {
		let said = usage();
		assert!(said.contains("/models"), "{said}");
		assert!(said.contains("/models install <id>"), "{said}");
		assert!(said.contains("/models remove <id>"), "{said}");
	}
}
