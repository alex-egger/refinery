//! `/setup`: how this session is set up, and saving an API key from inside the UI.
//!
//! A bare `/setup` is the card: what this session answers through, what the files on disk say
//! now, where the configuration lives and whether it holds a key, and which models are on this
//! machine. `/setup key` opens the prompt that takes a key without showing it; the loop answers
//! it, and the key is saved in the user's own configuration file.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use refinery_base::ModelSpec;
use refinery_base::{
	Result,
	dotenv::{Env, Provider},
};
use refinery_models::models;
use refinery_tui::cards::{body, dim};
use refinery_tui::theme::{ACCENT_ERR, ACCENT_OK, TEXT_DIM};
use refinery_tui::{SecretPrompt, api_key_prompt};

use super::{CommandCtx, parsing::SlashOutcome};

/// `/setup` on its own is the card; `key` opens the prompt; anything else is the usage.
pub(super) fn handle_setup_command(
	ctx: &mut CommandCtx<'_>,
	arg: &str,
) -> Result<SlashOutcome> {
	match arg.trim() {
		"" => {
			let card = card(ctx.provider, ctx.current_model);
			ctx.tui.commit_system_note("setup", card)?;
			Ok(SlashOutcome::Continue)
		}
		"key" => Ok(SlashOutcome::AskKey(key_prompt())),
		other => {
			ctx.tui.commit_error(&format!(
				"'{other}' is not something /setup takes: it is /setup, or /setup key"
			))?;
			Ok(SlashOutcome::Continue)
		}
	}
}

/// The card: what this session answers through beside what the files say now, the configuration
/// file, and the models on this machine.
fn card(session_provider: Provider, session_model: &ModelSpec) -> Vec<Line<'static>> {
	let mut lines: Vec<Line<'static>> = vec![row(
		"this session",
		&format!("{session_provider} · {session_model}"),
	)];
	match Env::new() {
		Ok(on_disk) => {
			lines.push(row(
				"on disk now",
				&format!("{} · {}", on_disk.provider, on_disk.source),
			));
			if on_disk.provider != session_provider {
				lines.push(Line::from(dim(
					"those two differ: restart refinery to answer through what is on disk",
				)));
			}
		}
		Err(error) => lines.push(Line::from(Span::styled(
			format!("the configuration on disk did not read: {error}"),
			Style::default().fg(ACCENT_ERR),
		))),
	}
	lines.push(row("config file", &config_line()));
	lines.push(Line::default());
	for model in models::all() {
		lines.push(model_row(model));
	}
	lines.push(Line::default());
	lines.push(Line::from(dim(
		"/setup key saves an API key · /models search <words> finds a model on Hugging Face · \
		 /models install <id> fetches a model",
	)));
	lines
}

/// One row: what it is, and what it says.
fn row(label: &str, value: &str) -> Line<'static> {
	Line::from(vec![
		Span::styled(format!("{label:<14}"), Style::default().fg(TEXT_DIM)),
		body(value.to_string()),
	])
}

/// Where the user's configuration file is, and whether it holds a key. The key itself is never
/// read out here: only whether one is there.
fn config_line() -> String {
	let Some(path) =
		refinery_base::dotenv::user_config_dir().map(|dir| dir.join("config.toml"))
	else {
		return "no configuration directory on this machine".to_string();
	};
	if !path.is_file() {
		return format!("{} · not there yet", path.display());
	}
	let holds = std::fs::read_to_string(&path)
		.ok()
		.and_then(|text| toml::from_str::<toml::Table>(&text).ok())
		.is_some_and(|table| {
			["personal", "api_key"].iter().any(|name| {
				table
					.get(*name)
					.and_then(toml::Value::as_str)
					.is_some_and(|key| !key.trim().is_empty())
			})
		});
	format!(
		"{} · {}",
		path.display(),
		if holds { "holds a key" } else { "holds no key" }
	)
}

/// One model, as the card reads it.
fn model_row(model: &'static models::Model) -> Line<'static> {
	let here = models::installed(model);
	let (glyph, colour) = if here {
		("● ", ACCENT_OK)
	} else {
		("○ ", TEXT_DIM)
	};
	Line::from(vec![
		Span::styled(glyph.to_string(), Style::default().fg(colour)),
		body(model.title.to_string()),
		dim(format!(
			"  {} · {}",
			models::size(model.bytes()),
			if here { "here" } else { "not here" }
		)),
	])
}

/// The prompt for a key typed in a session that is already running.
fn key_prompt() -> SecretPrompt {
	api_key_prompt(
		"This session keeps the key it started with: restart refinery to answer through this one.",
	)
}

#[cfg(test)]
mod tests;
