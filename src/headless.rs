//! Headless JSON control facade for swarm orchestration: the `refinery swarm` command over the
//! swarm's [`SwarmControl`].
//!
//! Exposes a short-lived CLI interface for inspecting and mutating durable
//! Convoy state without running the interactive TUI or a background worker host.

use std::{io::Read, process::ExitCode};

use serde_json::{Value, json};

use crate::AgentLoop;
use refinery_base::Error;
use refinery_base::error::Context as _;
use refinery_swarm::headless::SwarmControl;

/// Read and validate JSON payload text from an input reader (such as stdin).
pub fn parse_cli_payload_from_reader(reader: &mut impl Read) -> Result<String, Error> {
	let mut buf = String::new();
	reader
		.read_to_string(&mut buf)
		.context("failed to read from stdin")?;
	let trimmed = buf.trim();
	if trimmed.is_empty() {
		return Err("empty JSON payload from stdin".into());
	}
	Ok(trimmed.to_string())
}

/// Parse CLI arguments into a raw JSON string.
///
/// Accepts `['<json-object>']` or `['-']` (reading from stdin).
pub fn parse_cli_payload(args: &[String]) -> Result<String, Error> {
	if args.is_empty() {
		return Err(
			"missing payload argument for `swarm` command; pass '<json-object>' or '-' to read from stdin"
				.into(),
		);
	}
	if args.len() > 1 {
		return Err("unexpected extra arguments for `swarm` command".into());
	}
	let arg = &args[0];
	if arg == "-" {
		parse_cli_payload_from_reader(&mut std::io::stdin())
	} else {
		let trimmed = arg.trim();
		if trimmed.is_empty() {
			return Err("empty JSON payload argument".into());
		}
		Ok(trimmed.to_string())
	}
}

/// Run a headless payload string and return `(stdout_json, is_success)`. For the tests.
#[cfg(test)]
pub async fn execute_headless_str(raw: &str) -> (String, bool) {
	let value: Value = match serde_json::from_str(raw) {
		Ok(v) => v,
		Err(err) => {
			let err_val = json!({
				"error": format!("invalid JSON payload: {err}")
			});
			return (serde_json::to_string_pretty(&err_val).unwrap(), false);
		}
	};

	if !value.is_object() {
		let err_val = json!({
			"error": "JSON payload must be an object"
		});
		return (serde_json::to_string_pretty(&err_val).unwrap(), false);
	}

	match SwarmControl::execute_json(value).await {
		Ok(result) => (serde_json::to_string_pretty(&result).unwrap(), true),
		Err(err) => (serde_json::to_string_pretty(&err).unwrap(), false),
	}
}

/// Execute the headless swarm CLI command, printing exactly one machine-readable JSON value
/// to stdout and routing diagnostics to stderr.
pub fn run_swarm_cli(args: &[String]) -> ExitCode {
	let rt = match tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
	{
		Ok(rt) => rt,
		Err(err) => {
			eprintln!("error: failed to initialize tokio runtime: {err}");
			let err_val = json!({
				"error": format!("failed to initialize tokio runtime: {err}")
			});
			print_json(&err_val);
			return ExitCode::FAILURE;
		}
	};
	rt.block_on(run_swarm_cli_async(args))
}

/// Print `value` as JSON on stdout, which is what a caller of this facade reads. A value
/// that cannot be encoded is a bug in this build; stdout still has to be JSON a caller can
/// parse, so the failure is reported as an object of its own and the detail goes to stderr.
fn print_json<T: serde::Serialize>(value: &T) {
	match serde_json::to_string_pretty(value) {
		Ok(text) => refinery_base::out::print(&format!("{text}\n")),
		Err(error) => {
			eprintln!("error: this answer could not be encoded as JSON: {error}");
			refinery_base::out::print(
				"{\"error\":\"this answer could not be encoded as JSON\"}\n",
			);
		}
	}
}

pub async fn run_swarm_cli_async(args: &[String]) -> ExitCode {
	// A subagent's server is mounted by name, and no registry is built on this road.
	refinery_catalog::arm_mounting();
	if args
		.first()
		.is_some_and(|arg| arg == "--help" || arg == "-h")
	{
		let help = json!({
			"usage": "refinery swarm --headless '<json-object>' | refinery swarm --headless -",
			"description": "Headless JSON control facade for swarm orchestration",
			"supported_actions": [
				"list",
				"show",
				"status",
				"health",
				"escalations",
				"worktrees",
				"config",
				"scheduler (status only)",
				"formulas",
				"create (dispatch=false)",
				"formula (dispatch=false)"
			],
			"rejected_actions": [
				"dispatch",
				"refinery",
				"resolve",
				"resolve_escalation",
				"scheduler pause/resume/start"
			],
			"lifecycle_limits": "Background workers and process-local supervisor controls require the long-lived host; headless scheduler status reads durable tasks but does not observe live pause state"
		});
		eprintln!(
			"Usage: refinery swarm --headless '<json-object>' | refinery swarm --headless -"
		);
		print_json(&help);
		return ExitCode::SUCCESS;
	}

	let raw = match parse_cli_payload(args) {
		Ok(raw) => raw,
		Err(err) => {
			eprintln!("error: {err}");
			let err_val = json!({ "error": err.to_string() });
			print_json(&err_val);
			return ExitCode::FAILURE;
		}
	};

	let value: Value = match serde_json::from_str(&raw) {
		Ok(v) => v,
		Err(err) => {
			eprintln!("error: invalid JSON payload: {err}");
			let err_val = json!({
				"error": format!("invalid JSON payload: {err}")
			});
			print_json(&err_val);
			return ExitCode::FAILURE;
		}
	};

	if !value.is_object() {
		eprintln!("error: JSON payload must be an object");
		let err_val = json!({
			"error": "JSON payload must be an object"
		});
		print_json(&err_val);
		return ExitCode::FAILURE;
	}

	if let Err(err) = AgentLoop::initialize_from_workspace() {
		eprintln!("diagnostics: persistence initialization error: {err}");
		let err_val = json!({
			"error": format!("convoy persistence initialization failed: {err}")
		});
		print_json(&err_val);
		return ExitCode::FAILURE;
	}

	match SwarmControl::execute_json(value).await {
		Ok(result) => {
			print_json(&result);
			ExitCode::SUCCESS
		}
		Err(err) => {
			eprintln!("diagnostics: action rejected or failed: {}", err.error);
			print_json(&err);
			ExitCode::FAILURE
		}
	}
}

#[cfg(test)]
mod tests;
