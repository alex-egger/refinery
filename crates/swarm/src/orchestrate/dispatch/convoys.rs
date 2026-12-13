//! The convoy-shaped actions: creating one, the built-in formulas, and the list/show views.

use crate::{
	convoy::{get_convoy, list_convoys},
	formulas::BUILTIN_FORMULAS,
};

use super::super::args::{SwarmOrchestrateArgs, required};
use super::super::render::{
	COMPACT_CONVOY_LIMIT, compact_convoy_list, compact_convoy_show,
	render_compact_convoy_list, render_compact_convoy_show, render_convoy,
};
use super::{wants_compact, wants_json};
use refinery_base::Error;

/// `create` and `formula` build a Convoy from the same argument shape.
pub(super) fn create<'a>(
	args: &'a SwarmOrchestrateArgs,
) -> refinery_base::BoxedFuture<'a, Result<String, Error>> {
	std::boxed::Box::pin(create_chain(args))
}

async fn create_chain(args: &SwarmOrchestrateArgs) -> Result<String, Error> {
	crate::orchestrate_args::run(args).await
}

/// The built-in formulas, one per line.
pub(super) fn formulas() -> Result<String, Error> {
	Ok(BUILTIN_FORMULAS
		.iter()
		.map(|f| format!("{} — {}", f.name, f.summary))
		.collect::<Vec<_>>()
		.join("\n"))
}

/// Every Convoy, compact by default, or as JSON when asked.
pub(super) fn list(args: &SwarmOrchestrateArgs) -> Result<String, Error> {
	let convoys = list_convoys();
	if wants_json(args) {
		let payload = if wants_compact(args) {
			serde_json::to_string_pretty(&compact_convoy_list(&convoys, COMPACT_CONVOY_LIMIT))
		} else {
			serde_json::to_string_pretty(&convoys)
		};
		return payload.map_err(|e| e.to_string()).map_err(Error::from);
	}
	if convoys.is_empty() {
		return Ok("No Convoys. Use action=create or action=formula.".to_string());
	}
	if wants_compact(args) {
		return Ok(render_compact_convoy_list(&convoys));
	}
	Ok(convoys
		.iter()
		.map(|c| {
			let statuses = c
				.tasks
				.iter()
				.map(|t| format!("{}:{}", t.id, t.status.as_str()))
				.collect::<Vec<_>>()
				.join(", ");
			format!("{} — {} [{}]", c.id, c.title, statuses)
		})
		.collect::<Vec<_>>()
		.join("\n"))
}

/// One Convoy by id, compact by default, or as JSON when asked.
pub(super) fn show(args: &SwarmOrchestrateArgs) -> Result<String, Error> {
	let id = required(args.convoy_id.as_deref(), "convoy_id")?;
	let convoy = get_convoy(id).ok_or_else(|| format!("unknown convoy `{id}`"))?;
	if wants_json(args) {
		let payload = if wants_compact(args) {
			serde_json::to_string_pretty(&compact_convoy_show(&convoy))
		} else {
			serde_json::to_string_pretty(&convoy)
		};
		return payload.map_err(|e| e.to_string()).map_err(Error::from);
	}
	if wants_compact(args) {
		return Ok(render_compact_convoy_show(&convoy));
	}
	Ok(render_convoy(&convoy))
}
