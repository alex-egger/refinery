//! Thin TUI adapters for the native `swarm_orchestrate` action interface.

use ratatui::text::Line;
use serde_json::{Value, json};

#[allow(unused_imports)]
pub(super) use super::swarm_jobs::{
	SwarmJobMessage, SwarmJobResult, SwarmJobShutdown, clear_job_sink, job_sink,
	prune_job_handles, session_has_live_swarm_jobs, set_job_sink, shutdown_swarm_jobs,
	spawn_swarm_job,
};
#[cfg(test)]
#[allow(unused_imports)]
pub(super) use super::swarm_jobs::{swarm_job_future, track_job_handle, tracked_job_count};

use crate::loop_v1::proofpatch::{compile_change_spec, load_change_spec};
use crate::{
	Result,
	loop_v1::{swarm::orchestrate::execute_swarm_action_json, tui::InlineTui},
};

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

fn proofpatch_payload(arg: &str) -> std::result::Result<Value, String> {
	let path = arg.strip_prefix("run ").map(str::trim).filter(|path| !path.is_empty()).ok_or_else(|| "Usage: /proofpatch run <spec.toml> (then /refinery <convoy-id> to approve landing)".to_string())?;
	let spec = load_change_spec(path)?;
	compile_change_spec(&spec, true)
}
fn parse_bool(raw: &str) -> std::result::Result<bool, String> {
	match raw.trim().to_ascii_lowercase().as_str() {
		"on" | "true" | "yes" | "1" => Ok(true),
		"off" | "false" | "no" | "0" => Ok(false),
		_ => Err(format!("expected on/off, got `{raw}`")),
	}
}

fn swarm_payload(arg: &str) -> std::result::Result<Value, String> {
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
				.map_err(|e| e.to_string())?;
			Ok(json!({"action": "config", "max_depth": depth}))
		}
		"witness" | "auto-worktree" | "auto-refinery" => {
			let enabled = parse_bool(rest.first().ok_or("expected on/off")?)?;
			let key = match sub {
				"witness" => "witness_enabled",
				"auto-worktree" => "auto_worktree",
				_ => "auto_refinery",
			};
			Ok(json!({"action": "config", key: enabled}))
		}
		"scheduler" => match rest.as_slice() {
			[] => Ok(json!({"action": "scheduler", "scheduler_action": "status"})),
			[id] => Ok(json!({
				"action": "scheduler", "scheduler_action": "status", "convoy_id": id
			})),
			_ => Err("usage: /swarm scheduler [convoy-id]".to_string()),
		},
		"pause" | "resume" | "start" => match rest.as_slice() {
			[id] => Ok(json!({
				"action": "scheduler", "scheduler_action": sub, "convoy_id": id
			})),
			_ => Err(format!("usage: /swarm {sub} <convoy-id>")),
		},
		"help" => Err(
			"/swarm [status|scheduler [ID]|pause ID|resume ID|start ID|mode mayor|standard|depth N|witness on|off|auto-worktree on|off|auto-refinery on|off]"
				.to_string(),
		),
		_ => Err(format!("unknown /swarm subcommand `{sub}`")),
	}
}

fn convoy_payload(arg: &str) -> std::result::Result<Value, String> {
	let arg = arg.trim();
	if arg.is_empty() || arg == "list" {
		return Ok(json!({"action": "list"}));
	}
	if let Some(raw) = arg.strip_prefix("new ") {
		let mut value: Value = serde_json::from_str(raw.trim())
			.map_err(|e| format!("/convoy new expects a JSON object: {e}"))?;
		value["action"] = json!("create");
		return Ok(value);
	}
	if let Some(raw) = arg.strip_prefix("formula ") {
		let raw = raw.trim();
		if raw.starts_with('{') {
			let mut value: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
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
		"show" | "dispatch" => Err(format!("usage: /convoy {sub} <convoy-id>")),
		_ => Err(
			"usage: /convoy [list|show ID|dispatch ID|new JSON|formula NAME [TITLE GOAL]]"
				.to_string(),
		),
	}
}

async fn commit_payload(tui: &mut InlineTui, title: &str, payload: Value) -> Result<()> {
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
				error,
			},
		)?,
	}
	Ok(())
}

/// Called exclusively from the main TUI event loop; never from a spawned job.
pub(super) fn render_swarm_job_result(
	tui: &mut InlineTui,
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

fn escalations_payload(arg: &str) -> std::result::Result<Value, String> {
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
	let id = id.parse::<usize>().map_err(|e| e.to_string())?;
	let remainder = remainder.trim();
	let (requeue, resolution) = remainder
		.strip_prefix("--requeue")
		.map(|rest| (true, rest.trim()))
		.unwrap_or((false, remainder));
	if resolution.is_empty() {
		return Err("an escalation resolution is required".to_string());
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
	tui: &mut InlineTui,
) -> Result<()> {
	let payload = match command {
		"proofpatch" => proofpatch_payload(arg),
		"swarm" => swarm_payload(arg),
		"convoy" => convoy_payload(arg),
		"refinery" => {
			let mut parts = arg.split_whitespace();
			let id = parts.next().unwrap_or_default();
			if id.is_empty() {
				Err("usage: /refinery <convoy-id> [--no-prune]".to_string())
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
		_ => Err(format!("unsupported swarm command `{command}`")),
	};
	let payload = match payload {
		Ok(payload) => payload,
		Err(error) => {
			tui.commit_error(&error)?;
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
mod tests {
	use super::*;

	#[test]
	fn escalation_resolution_preserves_requeue_and_free_text() {
		let payload =
			escalations_payload("resolve 7 --requeue Retry only src/lib.rs").unwrap();
		assert_eq!(payload["escalation_id"], 7);
		assert_eq!(payload["requeue"], true);
		assert_eq!(payload["resolution"], "Retry only src/lib.rs");
		assert!(escalations_payload("resolve nope hello").is_err());
	}

	#[test]
	fn parses_mode_and_convoy_json_without_beads() {
		assert_eq!(
			swarm_payload("mode mayor").unwrap(),
			json!({"action": "config", "mode": "mayor"})
		);
		let payload = convoy_payload(r#"new {"title":"T","goal":"G","tasks":[]}"#).unwrap();
		assert_eq!(payload["action"], "create");
		assert_eq!(payload["title"], "T");
	}

	#[test]
	fn classifies_dispatch_refinery_and_scheduler_catch_up_as_deferred() {
		assert_eq!(
			classify_swarm_work(
				"convoy",
				json!({"action": "dispatch", "convoy_id": "convoy-1"})
			),
			SwarmWork::Deferred {
				title: "convoy convoy-1".to_string(),
				payload: json!({"action": "dispatch", "convoy_id": "convoy-1"}),
			}
		);
		assert!(matches!(
			classify_swarm_work(
				"refinery",
				json!({"action": "refinery", "convoy_id": "convoy-2", "prune": false})
			),
			SwarmWork::Deferred { .. }
		));
		for payload in [
			json!({"action": "create", "dispatch": true}),
			json!({"action": "formula", "formula": "swift"}),
			json!({"action": "show", "convoy_id": "convoy-1"}),
			json!({"action": "config", "mode": "mayor"}),
			json!({"action": "escalations"}),
			json!({"action": "prune"}),
		] {
			assert!(matches!(
				classify_swarm_work("convoy", payload.clone()),
				SwarmWork::Inline(ref inline) if inline == &payload
			));
		}
	}

	#[test]
	fn parses_scheduler_status_and_controls() {
		assert_eq!(
			swarm_payload("scheduler").unwrap(),
			json!({"action": "scheduler", "scheduler_action": "status"})
		);
		assert_eq!(
			swarm_payload("scheduler convoy-7").unwrap(),
			json!({
				"action": "scheduler", "scheduler_action": "status", "convoy_id": "convoy-7"
			})
		);
		for operation in ["pause", "resume", "start"] {
			assert_eq!(
				swarm_payload(&format!("{operation} convoy-7")).unwrap(),
				json!({
					"action": "scheduler", "scheduler_action": operation, "convoy_id": "convoy-7"
				})
			);
			assert!(swarm_payload(operation).is_err());
			assert!(swarm_payload(&format!("{operation} convoy-7 extra")).is_err());
		}
		assert!(swarm_payload("scheduler one two").is_err());
		// The pre-existing status command remains the config action.
		assert_eq!(
			swarm_payload("status").unwrap(),
			json!({"action": "config"})
		);
	}

	#[test]
	fn scheduler_resume_and_start_are_deferred_but_status_and_pause_are_inline() {
		for operation in ["resume", "start"] {
			let payload = json!({
				"action": "scheduler", "scheduler_action": operation, "convoy_id": "convoy-9"
			});
			assert_eq!(
				classify_swarm_work("swarm", payload.clone()),
				SwarmWork::Deferred {
					title: "swarm convoy-9".to_string(),
					payload,
				}
			);
		}
		for payload in [
			json!({"action": "scheduler", "scheduler_action": "status"}),
			json!({
				"action": "scheduler", "scheduler_action": "pause", "convoy_id": "convoy-9"
			}),
		] {
			assert!(matches!(
				classify_swarm_work("swarm", payload.clone()),
				SwarmWork::Inline(inline) if inline == payload
			));
		}
	}
}
#[cfg(test)]
mod proofpatch_command_tests {
	use super::{SwarmWork, classify_swarm_work, proofpatch_payload};

	#[test]
	fn proofpatch_run_compiles_to_deferred_create() {
		let payload = proofpatch_payload("run benchmarks/proofpatch/minimal.toml").unwrap();
		assert_eq!(payload["dispatch"], true);
		assert_eq!(payload["tasks"][0]["contract"]["manual_landing"], true);
		assert!(matches!(
			classify_swarm_work("proofpatch", payload),
			SwarmWork::Deferred { .. }
		));
	}

	#[test]
	fn proofpatch_rejects_ambiguous_invocation() {
		assert!(proofpatch_payload("").unwrap_err().contains("Usage"));
		assert!(
			proofpatch_payload("create anything.toml")
				.unwrap_err()
				.contains("Usage")
		);
	}
}
