//! `/models`: the models this machine can run, which of them are here, and putting one on or
//! taking one off.
//!
//! A bare `/models` is the list, one line a model. `search <words>` asks the publishers of
//! the Hugging Face Hub what they offer, as a background job, and its answer lands as a card
//! of its own. `install <id>` chooses the model and starts the download as a background job,
//! the way `/audit` starts its run: the job's line says how it ended, and the deck over the
//! input box says how far the bytes have come while it runs. An id with a `/` in it names a
//! repository on Hugging Face; the job asks the Hub for it before it fetches, and a model
//! picked there is asked for a few tokens once it is here — a job answers with one card, so
//! the download's sentence and the check's share it. `use <id>` names the chat model that
//! answers, and takes effect at the next start: this session's server was started with the
//! one it runs on. `remove <id>` takes one off, and the chat model the session runs on
//! stays. The decisions are kept in pure functions that take the catalog and the facts as
//! arguments, so the tests never touch the cache on this machine.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::swarm_jobs::{job_sink, swarm_job_future, track_job_handle};
use refinery_base::{Result, dotenv::Provider};
use refinery_models::{
	hub::{self, Hit},
	local,
	machine::{self, Machine},
	models,
};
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

/// `/models` on its own is the list; `search`, `install`, `use` and `remove` take what they
/// take; anything else is the usage, the way `/mcp` gives its own.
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
		"search" => search(tui, id).await,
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
	models::all()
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
		"/models search <words> · /models install <id> · /models remove <id> · /models use <id>",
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
		models::all()
			.iter()
			.map(|model| model.id)
			.collect::<Vec<_>>()
			.join(" · ")
	)
}

/// The error for an id nothing here answers to. An id with a `/` in it names a repository on
/// Hugging Face, not a model that is missing: install asks the Hub for it, and whose
/// repositories are offered is said. A plain id is not a model here, and the ids that are are
/// named.
fn no_such_model(id: &str) -> String {
	if id.contains('/') {
		return format!(
			"'{id}' is not a model on this machine: /models install {id} asks the Hugging Face \
			 Hub for it, where its publisher is one of {}",
			hub::PUBLISHERS.join(", ")
		);
	}
	unknown_model(id)
}

/// The repository an id names, and the file named after the `@`, where the id names one: an id
/// with a `/` in it is `<org>/<name>` or `<org>/<name>@<file>` on Hugging Face. A plain id is
/// not a repository; it is one of the models here.
fn repository_of(id: &str) -> Option<(&str, Option<&str>)> {
	let (repo, file) = match id.rsplit_once('@') {
		Some((repo, file)) => (repo, Some(file)),
		None => (id, None),
	};
	repo.contains('/').then_some((repo, file))
}

/// The error for an id that is not one of the chat models, with the ids that are. An id the
/// catalog has not is the same error as anywhere else.
fn not_a_chat_model(id: &str) -> String {
	if models::find(id).is_none() {
		return no_such_model(id);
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
	"usage: /models | /models search <words> | /models install <id or org/name[@file]> | \
	 /models use <id> | /models remove <id>"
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

/// What installing pins, and how another quantisation is had: the last line of the search's
/// card.
const PINNED_LINE: &str = "the file is pinned to its commit and its checksum when it is installed · /models install <org>/<name>@<file> takes another quantisation";

/// The search's card, as the job answers it: the heading, a row a hit — marked where the model
/// is a mixture of experts — with the install line under it, and what installing pins. Nothing
/// was offered: who was asked, and for what.
fn search_lines(hits: &[Hit], machine: Machine, words: &str) -> Vec<String> {
	if hits.is_empty() {
		let asked = hub::PUBLISHERS.join(", ");
		return vec![match words {
			"" => format!("Nothing was offered from {asked}."),
			words => format!("Nothing was offered for “{words}” from {asked}."),
		}];
	}
	let mut lines = vec![format!(
		"{} models from Hugging Face, mixture-of-experts first",
		hits.len()
	)];
	for hit in hits {
		// A mixture-of-experts model answers at the pace of its active parameters, so it is
		// the one marked; the Hub's search has already put those first.
		let mark = if hit.is_moe() { "◆ " } else { "  " };
		lines.push(format!("{mark}{}  {}", hit.title, hit.note(machine)));
		lines.push(format!("  /models install {}", hit.repo));
	}
	lines.push(PINNED_LINE.to_string());
	lines
}

/// The note the search commits as it starts: what it is out asking, and where the answer lands.
fn searching_lines(words: &str) -> Vec<Line<'static>> {
	let asking = match words {
		"" => "the publishers are being asked what they offer".to_string(),
		words => format!("the publishers are being asked what they offer for “{words}”"),
	};
	vec![Line::from(dim(format!(
		"{asking} · a card lands here when they answer"
	)))]
}

/// `search <words>`: what the publishers offer, as a background job, the way `install` starts
/// its download. No words asks after the popular ones. The answer is a card of its own; an
/// error is committed in its place.
async fn search(tui: &mut dyn FrontEnd, words: &str) -> Result<SlashOutcome> {
	let Some((session, tx)) = job_sink() else {
		tui.commit_error(
			"no job sink is open for this tab, so the search has nowhere to report; start it \
			 again from the session itself",
		)?;
		return Ok(SlashOutcome::Continue);
	};
	tui.commit_system_note("searching Hugging Face", searching_lines(words))?;
	let interactive_session = current_interactive_session();
	let scope = SessionScope::capture();
	let run = swarm_job_future(
		"searching Hugging Face".to_string(),
		search_job(words.to_string()),
		session,
		interactive_session,
		tx,
	);
	let handle = spawn_with_session_scope(scope, run);
	track_job_handle(handle, interactive_session);
	Ok(SlashOutcome::Continue)
}

/// The search itself, as a job's future: the Hub is asked, the machine is read once for the fit
/// words of the notes, and the card is the answer.
async fn search_job(words: String) -> Result<String> {
	let hub = hub::Hub::new()?;
	let hits = hub.search(&words).await?;
	let machine = machine::machine();
	Ok(search_lines(&hits, machine, &words).join("\n"))
}

/// `install <id>`: choose the model, so it is fetched again without asking if it is ever
/// missing, and start the download as a background job. An id with a `/` in it names a
/// repository on Hugging Face, and the Hub is asked for it first.
async fn install(tui: &mut dyn FrontEnd, id: &str) -> Result<SlashOutcome> {
	if let Some(model) = models::find(id) {
		return install_model(tui, model).await;
	}
	match repository_of(id) {
		Some((repo, file)) => hub_install(tui, id, repo, file).await,
		None => {
			tui.commit_error(&unknown_model(id))?;
			Ok(SlashOutcome::Continue)
		}
	}
}

/// `install <id>` for a model the table has: `is here already` where it is on the machine, the
/// download where it is not. A model picked from Hugging Face is told how to be made to answer,
/// for installing one does not name it the one that answers.
async fn install_model(
	tui: &mut dyn FrontEnd,
	model: &'static models::Model,
) -> Result<SlashOutcome> {
	if models::installed(model) {
		let mut lines = vec![Line::from(body(format!("{} is here already", model.title)))];
		if models::is_picked(model) {
			lines.push(Line::from(dim(use_line(model.id))));
		}
		tui.commit_system_note("models", lines)?;
		return Ok(SlashOutcome::Continue);
	}
	fetch_job(tui, model).await
}

/// `install <org>/<name>`: ask the Hub for the repository as a background job, and let the job
/// take it from there. One download runs at a time, as for a model of the catalogue.
async fn hub_install(
	tui: &mut dyn FrontEnd,
	id: &str,
	repo: &str,
	file: Option<&str>,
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
	tui.commit_system_note(&format!("installing {id}"), hub_install_lines(id))?;
	let interactive_session = current_interactive_session();
	let scope = SessionScope::capture();
	let title = format!("installing {id}");
	let repo = repo.to_string();
	let file = file.map(str::to_string);
	let run = swarm_job_future(
		title,
		hub_install_job(repo, file),
		session,
		interactive_session,
		tx,
	);
	let handle = spawn_with_session_scope(scope, run);
	track_job_handle(handle, interactive_session);
	Ok(SlashOutcome::Continue)
}

/// The note the install of a repository commits as it starts: the Hub is asked for it first,
/// and where the download's progress is read once it starts.
fn hub_install_lines(id: &str) -> Vec<Line<'static>> {
	vec![Line::from(dim(format!(
		"the Hub is asked for {id} first, and the file comes down after it · the line over \
		 the input box says how far it has got"
	)))]
}

/// The install of a repository as a job's future: the Hub is asked for the repository, the
/// quant named after the `@` or the one the search would fetch is taken, and the pick is
/// recorded and chosen. What any model gets follows: `is here already` where it is on the
/// machine, the download where it is not, and for a picked model the check beside it.
async fn hub_install_job(repo: String, file: Option<String>) -> Result<String> {
	let hub = hub::Hub::new()?;
	let hit = hub.repository(&repo).await?;
	let quant = match file.as_deref() {
		Some(file) => match hit.quant(file) {
			Some(quant) => quant,
			None => {
				let files = hit
					.quants
					.iter()
					.map(|quant| quant.file.as_str())
					.collect::<Vec<_>>()
					.join(", ");
				return Err(format!("{repo} has no file {file}: its files are {files}").into());
			}
		},
		None => hit
			.default_quant()
			.ok_or_else(|| format!("{repo} has no file to fetch"))?,
	};
	let model = models::pick(models::hub_pick(&hit, quant))?;
	if models::installed(model) {
		return Ok([
			format!("{} is here already", model.title),
			use_line(model.id),
		]
		.join("\n"));
	}
	let fetched = models::fetch(model).await?;
	let checked = check_of(model).await;
	Ok(picked_install_lines(&fetched, model.id, check_said(&checked)).join("\n"))
}

/// The future a fetch job runs: the download's own line for a model of the catalogue, and for
/// a picked one the check beside it — a job answers with one card, so the two sentences share
/// it.
fn fetch_future(
	model: &'static models::Model,
) -> refinery_base::BoxedFuture<'static, Result<String>> {
	if models::is_picked(model) {
		std::boxed::Box::pin(picked_fetch_job(model))
	} else {
		models::fetch(model)
	}
}

/// The download of a picked model as a job's future, with the check that follows it: the
/// model is asked for a few tokens once it is here, and how that went is in the same card.
async fn picked_fetch_job(model: &'static models::Model) -> Result<String> {
	let fetched = models::fetch(model).await?;
	let checked = check_of(model).await;
	Ok(picked_install_lines(&fetched, model.id, check_said(&checked)).join("\n"))
}

/// The check as the card says it: the line where the engine answered, and why it did not
/// where it did not.
fn check_said(checked: &Result<String, String>) -> Result<&str, &str> {
	match checked {
		Ok(line) => Ok(line.as_str()),
		Err(why) => Err(why.as_str()),
	}
}

/// The check that asks the engine itself, on the model's one file: its line where the engine
/// answered, and why it did not where it did not. What [`machine`] guesses from sizes is an
/// estimate; this settles whether the model really runs here.
async fn check_of(model: &'static models::Model) -> Result<String, String> {
	let file =
		models::dir(model).and_then(|dir| model.files.first().map(|file| dir.join(file.at)));
	match file {
		Some(file) => match local::check(&file).await {
			Ok(line) => Ok(line),
			Err(error) => Err(error.to_string()),
		},
		None => Err("no home directory: the models live in ~/.cache/refinery".to_string()),
	}
}

/// What makes a model that is here answer, as one line: `use` names it, and the switch takes
/// effect at the next start.
fn use_line(id: &str) -> String {
	format!("/models use {id} makes it answer from the next start")
}

/// The lines an install of a picked model answers with: the download's own line, the check's
/// under it, and how the model is made to answer. A check that did not pass is said with its
/// way out instead, and nothing is named for a model that did not pass it to answer with.
fn picked_install_lines(fetched: &str, id: &str, checked: Result<&str, &str>) -> Vec<String> {
	let mut lines = vec![fetched.to_string()];
	match checked {
		Ok(line) => {
			lines.push(line.to_string());
			lines.push(use_line(id));
		}
		Err(why) => {
			lines.push(format!("the check did not pass: {why}"));
			lines.push(format!("/models remove {id} takes it off"));
		}
	}
	lines
}

/// What removing says: gone where it was here, unchosen where it was not, and — for a model
/// picked from Hugging Face — no longer picked, either way.
fn removed_line(title: &str, was_here: bool, picked: bool) -> String {
	match (was_here, picked) {
		(true, false) => format!("{title} is gone"),
		(true, true) => format!("{title} is gone, and no longer picked"),
		(false, false) => format!("{title} was not on this machine, and stays unchosen"),
		(false, true) => format!("{title} was not on this machine, and is no longer picked"),
	}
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
	let run = swarm_job_future(title, fetch_future(model), session, interactive_session, tx);
	let handle = spawn_with_session_scope(scope, run);
	track_job_handle(handle, interactive_session);
	Ok(SlashOutcome::Continue)
}

/// `remove <id>`: unchoose the model and take its directory off this machine, whole or half
/// come down.
fn remove(tui: &mut dyn FrontEnd, id: &str, provider: Provider) -> Result<SlashOutcome> {
	let Some(model) = models::find(id) else {
		tui.commit_error(&no_such_model(id))?;
		return Ok(SlashOutcome::Continue);
	};
	if let Some(refusal) = removal_refusal(model, provider, models::served()) {
		tui.commit_error(&refusal)?;
		return Ok(SlashOutcome::Continue);
	}
	let was_here = models::installed(model);
	models::want(model, false)?;
	models::remove(model)?;
	let said = removed_line(model.title, was_here, models::is_picked(model));
	tui.commit_system_note("models", vec![Line::from(body(said))])?;
	// What the model is offered follows on its own: the loop looks at the models as it comes round.
	Ok(SlashOutcome::Continue)
}

#[cfg(test)]
mod tests;
