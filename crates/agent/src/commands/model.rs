//! `/model`: the card showing what is active, and switching to a model the provider serves.

use ratatui::text::Line;

use super::{CommandCtx, SlashOutcome};
use refinery_base::{
	ANTHROPIC_MODELS, CHEAP_MODEL, DEFAULT_MODEL, GLM_5_3, LOCAL_MODEL, ModelSpec,
	OPENAI_MODELS,
};
use refinery_base::{Result, dotenv::Provider};
use refinery_tui::cards::{accent_bold, dim, muted};

/// The models `/model` suggests on a provider: the presets on a compatible endpoint, and the
/// provider's own otherwise.
pub(super) fn switchable(provider: Provider) -> String {
	match provider {
		Provider::Compatible => {
			format!("kimi ({DEFAULT_MODEL}) · glm ({GLM_5_3}) · cheap ({CHEAP_MODEL})")
		}
		Provider::OpenAi => OPENAI_MODELS.join(" · "),
		Provider::Anthropic => ANTHROPIC_MODELS.join(" · "),
		Provider::Local => format!("local ({LOCAL_MODEL}), the one model this machine serves"),
	}
}

/// With no argument, show what is active; with one, switch to it.
pub(super) fn handle_model_command(
	ctx: &mut CommandCtx<'_>,
	arg: &str,
) -> Result<SlashOutcome> {
	if !arg.is_empty() {
		return switch_model(ctx, arg);
	}
	let provider = ctx.provider;
	let mut lines = vec![
		Line::from(vec![
			dim("active:  "),
			accent_bold(ctx.current_model.to_string()),
		]),
		Line::from(vec![dim("models:  "), muted(switchable(provider))]),
		Line::from(dim("/model <id> takes any model ID the provider serves")),
	];
	// With no key, the models that answer are the ones on this machine.
	if provider == Provider::Local {
		lines.push(Line::from(dim(
			"/models lists the models on this machine and puts one on or takes one off",
		)));
	}
	ctx.tui.commit_system_note("model configuration", lines)?;
	Ok(SlashOutcome::Continue)
}

/// Take an identifier this run can serve, or say on a card why it cannot.
fn switch_model(ctx: &mut CommandCtx<'_>, arg: &str) -> Result<SlashOutcome> {
	let provider = ctx.provider;
	// An identifier the run cannot take is a card, not a crash: an `Err` out of a
	// slash command is fatal to the terminal.
	let spec: ModelSpec = match arg.parse() {
		Ok(spec) => spec,
		Err(error) => {
			ctx.tui
				.commit_error(&format!("'{arg}' is not a model: {error}"))?;
			return Ok(SlashOutcome::Continue);
		}
	};
	// The server on this machine serves one model. Anywhere else it is a fresh
	// start away, with no key to remove.
	if provider == Provider::Local && spec != ModelSpec::Local {
		ctx.tui.commit_error(&format!(
			"'{arg}' is not served here: the server on this machine has one model, {LOCAL_MODEL}. Add an API key to use another."
		))?;
		return Ok(SlashOutcome::Continue);
	}
	if provider != Provider::Local && spec == ModelSpec::Local {
		ctx.tui.commit_error(&format!(
			"'{arg}' is the model on this machine, used when no API key is found. Start refinery with REFINERY_PROVIDER=local to try it."
		))?;
		return Ok(SlashOutcome::Continue);
	}
	// The presets are OpenRouter IDs, which only a compatible endpoint serves.
	if provider != Provider::Compatible && !matches!(spec, ModelSpec::Custom(_)) {
		ctx.tui.commit_error(&format!(
			"'{arg}' is an OpenRouter preset, and this key is on {provider}. `/model` lists the ones to use."
		))?;
		return Ok(SlashOutcome::Continue);
	}
	Ok(SlashOutcome::SwitchModel(spec))
}
