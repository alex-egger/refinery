//! Thin TUI adapters for the native `swarm_orchestrate` action interface.

use ratatui::text::Line;
use serde_json::{Value, json};

pub(super) use super::swarm_jobs::{
	SwarmJobMessage, SwarmJobResult, clear_job_sink, job_sink, prune_job_handles,
	session_has_live_swarm_jobs, set_job_sink, shutdown_swarm_jobs, spawn_swarm_job,
};

use refinery_base::Error;
use refinery_base::Result;
use refinery_base::error::Context as _;
use refinery_swarm::change_spec::{ChangeSpec, compile_change_spec, load_change_spec};
use refinery_swarm::orchestrate::execute_swarm_action_json;
use refinery_tui::FrontEnd;

/// Dispatch/Refinery and scheduler resume/start may run long-lived work outside the TUI loop.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SwarmWork {
	Inline(Value),
	Deferred { title: String, payload: Value },
}

fn classify_swarm_work(command: &str, payload: Value) -> SwarmWork {
	let action = payload.get("action").and_then(Value::as_str);
	let scheduler_action = payload.get("scheduler_action").and_then(Value::as_str);
	let deferred = command == "proofpatch"
		|| action.is_some_and(|action| {
			matches!(action, "dispatch" | "refinery")
				|| (action == "scheduler"
					&& scheduler_action
						.is_some_and(|operation| matches!(operation, "resume" | "start")))
		});
	if !deferred {
		return SwarmWork::Inline(payload);
	}
	let title = payload
		.get("convoy_id")
		.and_then(Value::as_str)
		.filter(|id| !id.is_empty())
		.map(|id| format!("{command} {id}"))
		.unwrap_or_else(|| command.to_string());
	SwarmWork::Deferred { title, payload }
}

/// The payload of `/proofpatch run <spec.toml>`: the contract read from the path, compiled into
/// the dispatch the swarm is asked for.
fn proofpatch_payload(arg: &str) -> std::result::Result<Value, Error> {
	proofpatch_payload_with(arg, load_change_spec)
}

/// The same with the reading of the contract given. The command reads it from the directory the
/// process was started in and refuses one from outside it, so a test hands it the file's text
/// rather than a path.
fn proofpatch_payload_with(
	arg: &str,
	load: impl Fn(&str) -> std::result::Result<ChangeSpec, Error>,
) -> std::result::Result<Value, Error> {
	let path = arg.strip_prefix("run ").map(str::trim).filter(|path| !path.is_empty()).ok_or_else(|| "Usage: /proofpatch run <spec.toml> (then /refinery <convoy-id> to approve landing)".to_string())?;
	let spec = load(path)?;
	compile_change_spec(&spec, true)
}
fn parse_bool(raw: &str) -> std::result::Result<bool, Error> {
	match raw.trim().to_ascii_lowercase().as_str() {
		"on" | "true" | "yes" | "1" => Ok(true),
		"off" | "false" | "no" | "0" => Ok(false),
		_ => Err(format!("expected on/off, got `{raw}`").into()),
	}
}

fn swarm_payload(arg: &str) -> std::result::Result<Value, Error> {
	let mut parts = arg.split_whitespace();
	let sub = parts.next().unwrap_or("status");
	let rest = parts.collect::<Vec<_>>();
	match sub {
		"status" | "config" => Ok(json!({"action": "config"})),
		"mayor" | "standard" => Ok(json!({"action": "config", "mode": sub})),
		"mode" => Ok(json!({
			"action": "config",
			"mode": rest.first().ok_or("usage: /swarm mode mayor|standard")?
		})),
		"depth" => {
			let depth = rest
				.first()
				.ok_or("usage: /swarm depth <1..=8>")?
				.parse::<usize>()
				.kept()?;
			Ok(json!({"action": "config", "max_depth": depth}))
		}
		"witness" | "auto-worktree" | "auto-refinery" | "local-orchestration" => {
			let enabled = parse_bool(rest.first().ok_or("expected on/off")?)?;
			let key = match sub {
				"witness" => "witness_enabled",
				"auto-worktree" => "auto_worktree",
				"local-orchestration" => "local_orchestration",
				_ => "auto_refinery",
			};
			Ok(json!({"action": "config", key: enabled}))
		}
		"scheduler" => match rest.as_slice() {
			[] => Ok(json!({"action": "scheduler", "scheduler_action": "status"})),
			[id] => Ok(json!({
				"action": "scheduler", "scheduler_action": "status", "convoy_id": id
			})),
			_ => Err("usage: /swarm scheduler [convoy-id]".into()),
		},
		"pause" | "resume" | "start" => match rest.as_slice() {
			[id] => Ok(json!({
				"action": "scheduler", "scheduler_action": sub, "convoy_id": id
			})),
			_ => Err(format!("usage: /swarm {sub} <convoy-id>").into()),
		},
		"help" => Err(
			"/swarm [status|scheduler [ID]|pause ID|resume ID|start ID|mode mayor|standard|depth N|witness on|off|auto-worktree on|off|auto-refinery on|off|local-orchestration on|off]"
				.into(),
		),
		_ => Err(format!("unknown /swarm subcommand `{sub}`").into()),
	}
}

fn convoy_payload(arg: &str) -> std::result::Result<Value, Error> {
	let arg = arg.trim();
	if arg.is_empty() || arg == "list" {
		return Ok(json!({"action": "list"}));
	}
	if let Some(raw) = arg.strip_prefix("new ") {
		let mut value: Value =
			serde_json::from_str(raw.trim()).context("/convoy new expects a JSON object")?;
		value["action"] = json!("create");
		return Ok(value);
	}
	if let Some(raw) = arg.strip_prefix("formula ") {
		let raw = raw.trim();
		if raw.starts_with('{') {
			let mut value: Value = serde_json::from_str(raw)?;
			value["action"] = json!("formula");
			return Ok(value);
		}
		let mut parts = raw.splitn(3, char::is_whitespace);
		let formula = parts.next().unwrap_or_default();
		let title = parts.next().unwrap_or("Formula Convoy").trim();
		let goal = parts.next().unwrap_or(title).trim();
		return Ok(json!({
			"action": "formula", "formula": formula, "title": title, "goal": goal
		}));
	}
	let mut parts = arg.splitn(2, char::is_whitespace);
	let sub = parts.next().unwrap_or("list");
	let id = parts.next().map(str::trim).unwrap_or_default();
	match sub {
		"show" | "dispatch" if !id.is_empty() => Ok(json!({"action": sub, "convoy_id": id})),
		"show" | "dispatch" => Err(format!("usage: /convoy {sub} <convoy-id>").into()),
		_ => Err(
			"usage: /convoy [list|show ID|dispatch ID|new JSON|formula NAME [TITLE GOAL]]"
				.into(),
		),
	}
}

async fn commit_payload(tui: &mut dyn FrontEnd, title: &str, payload: Value) -> Result<()> {
	match execute_swarm_action_json(payload).await {
		Ok(output) => render_swarm_job_result(
			tui,
			SwarmJobResult::Completed {
				title: title.to_string(),
				output,
			},
		)?,
		Err(error) => render_swarm_job_result(
			tui,
			SwarmJobResult::Failed {
				title: title.to_string(),
				error: error.to_string(),
			},
		)?,
	}
	Ok(())
}

/// Called exclusively from the main TUI event loop; never from a spawned job.
pub(super) fn render_swarm_job_result(
	tui: &mut dyn FrontEnd,
	result: SwarmJobResult,
) -> Result<()> {
	match result {
		SwarmJobResult::Completed { title, output } => tui.commit_system_note(
			&title,
			output
				.lines()
				.map(|line| Line::from(line.to_string()))
				.collect(),
		)?,
		SwarmJobResult::Failed { title, error } => {
			tui.commit_error(&format!("{title}: {error}"))?
		}
	}
	Ok(())
}

fn escalations_payload(arg: &str) -> std::result::Result<Value, Error> {
	let arg = arg.trim();
	let Some(rest) = arg.strip_prefix("resolve ") else {
		return Ok(json!({
			"action": "escalations",
			"unresolved_only": arg != "all" && arg != "--all"
		}));
	};
	let (id, remainder) = rest
		.split_once(char::is_whitespace)
		.ok_or("usage: /escalations resolve <id> [--requeue] <resolution>")?;
	let id = id.parse::<usize>().kept()?;
	let remainder = remainder.trim();
	let (requeue, resolution) = remainder
		.strip_prefix("--requeue")
		.map(|rest| (true, rest.trim()))
		.unwrap_or((false, remainder));
	if resolution.is_empty() {
		return Err("an escalation resolution is required".into());
	}
	Ok(json!({
		"action": "resolve_escalation",
		"escalation_id": id,
		"requeue": requeue,
		"resolution": resolution
	}))
}

pub(super) async fn handle_swarm_command(
	command: &str,
	arg: &str,
	tui: &mut dyn FrontEnd,
) -> Result<()> {
	let payload = match command {
		"proofpatch" => proofpatch_payload(arg),
		"swarm" => swarm_payload(arg),
		"convoy" => convoy_payload(arg),
		"refinery" => {
			let mut parts = arg.split_whitespace();
			let id = parts.next().unwrap_or_default();
			if id.is_empty() {
				Err("usage: /refinery <convoy-id> [--no-prune]".into())
			} else {
				Ok(json!({
					"action": "refinery", "convoy_id": id,
					"prune": !parts.any(|part| part == "--no-prune")
				}))
			}
		}
		"escalations" => escalations_payload(arg),
		"worktrees" => {
			if arg.trim().starts_with("prune") {
				Ok(json!({"action": "prune", "force": arg.contains("--force")}))
			} else {
				Ok(json!({"action": "worktrees"}))
			}
		}
		_ => Err(format!("unsupported swarm command `{command}`").into()),
	};
	let payload = match payload {
		Ok(payload) => payload,
		Err(error) => {
			tui.commit_error(&error.to_string())?;
			return Ok(());
		}
	};
	match classify_swarm_work(command, payload) {
		SwarmWork::Inline(payload) => commit_payload(tui, command, payload).await,
		SwarmWork::Deferred { title, payload } => match job_sink() {
			Some((session, tx)) => {
				spawn_swarm_job(title.clone(), payload, session, tx);
				tui.commit_system_note(
					"swarm job started",
					vec![Line::from(format!(
						"{title} is running in background; its result will appear here"
					))],
				)?;
				Ok(())
			}
			None => commit_payload(tui, command, payload).await,
		},
	}
}

#[cfg(test)]
mod proofpatch_command_tests;
#[cfg(test)]
mod tests;
