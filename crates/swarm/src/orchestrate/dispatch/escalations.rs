//! The escalation views, and resolving one with or without requeueing its task.

use crate::{
	convoy::{list_escalations, resolve_escalation},
	runtime::dispatch_ready_wave,
};
use refinery_base::Error;
use refinery_base::dotenv::Env;
use refinery_base::error::Context as _;

use super::super::args::{SwarmOrchestrateArgs, required};
use super::wants_json;

/// The escalation records, unresolved-only by default, or as JSON when asked.
pub(super) fn list(args: &SwarmOrchestrateArgs) -> Result<String, Error> {
	let records = list_escalations(args.unresolved_only.unwrap_or(true));
	if wants_json(args) {
		return serde_json::to_string_pretty(&records)
			.map_err(|e| e.to_string())
			.map_err(Error::from);
	}
	if records.is_empty() {
		return Ok("No matching escalations.".to_string());
	}
	Ok(records
		.iter()
		.map(|e| {
			format!(
				"#{id} {summary}{resolved}\n  {details}\n  Options: {options}",
				id = e.id,
				summary = e.summary,
				resolved = e
					.resolution
					.as_ref()
					.map(|r| format!(" [resolved: {r}]"))
					.unwrap_or_default(),
				details = e.details.lines().next().unwrap_or_default(),
				options = e.options.join(" | ")
			)
		})
		.collect::<Vec<_>>()
		.join("\n\n"))
}

/// Resolve one escalation, and dispatch the next wave of its Convoy when requeueing was asked
/// for.
pub(super) async fn resolve(args: &SwarmOrchestrateArgs) -> Result<String, Error> {
	let id = args
		.escalation_id
		.ok_or_else(|| "`escalation_id` is required".to_string())?;
	let resolution = required(args.resolution.as_deref(), "resolution")?;
	let requeue = args.requeue.unwrap_or(false);
	// The task that raised an escalation is not the one that settles it: a lead that could
	// resolve its own blocker was never really blocked. Another lead's escalation goes
	// through, and so does anything the interactive root resolves - that session is the
	// user's own, and no task context stands behind it.
	let raiser = list_escalations(false)
		.iter()
		.find(|record| record.id == id)
		.and_then(|record| record.subagent_id);
	let caller = refinery_tools::workspace::current_task_context()
		.as_ref()
		.and_then(|ctx| ctx.task_id);
	if raiser.is_some() && raiser == caller {
		return Err(format!(
			"escalation #{id} was raised by this task, and a task may not resolve its own \
			 escalation; another lead or the user resolves it"
		)
		.into());
	}
	let record = resolve_escalation(id, resolution, requeue)?;
	let mut output = format!("Resolved escalation #{id}.");
	if requeue && let Some(convoy_id) = record.convoy_id {
		let env = Env::new().context("env error")?;
		output.push('\n');
		output.push_str(&dispatch_ready_wave(&env, &convoy_id).await?);
	}
	Ok(output)
}
