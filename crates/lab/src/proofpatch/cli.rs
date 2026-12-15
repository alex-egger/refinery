//! Synchronous CLI facade over the existing short-lived Convoy controller.

use std::{process::ExitCode, time::Duration};

use serde_json::{Value, json};

use refinery_agent::AgentLoop;
use refinery_swarm::convoy::Convoy;
use refinery_swarm::headless::SwarmControl;

use refinery_swarm::change_spec::io::{current_root, read_bounded_regular};
use refinery_swarm::change_spec::{ChangeSpec, compile_change_spec, parse_change_spec};

use super::{bench::run_contract_bench, evidence::evidence_report};
use refinery_base::Error;
use refinery_base::error::Context as _;

fn usage() -> Value {
	json!({
		"command": "refinery proofpatch",
		"schema_version": 1,
		"usage": [
			"proofpatch compile SPEC.toml",
			"proofpatch create SPEC.toml",
			"proofpatch evidence CONVOY_ID --spec SPEC.toml",
			"proofpatch bench SUITE.toml"
		],
		"landing": "create never dispatches; allow_host_commit=false requires explicit interactive /refinery CONVOY_ID",
		"live_execution": "interactive /proofpatch run SPEC.toml dispatches through the existing supervisor; headless create is offline",
		"benchmark": "contract_v1 evaluates ChangeSpec/evidence semantics only; it does not run agents"
	})
}

fn load_spec(path: &str) -> Result<ChangeSpec, Error> {
	let root = current_root()?;
	parse_change_spec(&read_bounded_regular(&root, path)?)
}

fn runtime() -> Result<tokio::runtime::Runtime, Error> {
	tokio::runtime::Builder::new_multi_thread()
		.enable_all()
		.worker_threads(4)
		.max_blocking_threads(4)
		.thread_keep_alive(Duration::from_secs(1))
		.build()
		.context("cannot create Convoy control runtime")
}

fn initialize_control() -> Result<(), Error> {
	AgentLoop::initialize_from_workspace()
		.map(|_| ())
		.map_err(|error| error.to_string())
		.map_err(Error::from)
}

async fn create(path: &str) -> Result<Value, Error> {
	let spec = load_spec(path)?;
	let payload = compile_change_spec(&spec, false)?;
	initialize_control()?;
	SwarmControl::execute_json(payload)
		.await
		.map_err(|error| error.to_string())
		.map_err(Error::from)
}

async fn evidence(args: &[String]) -> Result<Value, Error> {
	let convoy_id = args.get(1).map(String::as_str).unwrap_or_default();
	if convoy_id.is_empty() {
		return Err("evidence requires CONVOY_ID".into());
	}
	let spec = match args.len() {
		2 => None,
		4 if args[2] == "--spec" => Some(load_spec(&args[3])?),
		_ => return Err("usage: proofpatch evidence CONVOY_ID [--spec SPEC.toml]".into()),
	};
	let payload = json!({
		"action": "show",
		"convoy_id": convoy_id,
		"json_output": true,
		"summary_only": false
	});
	initialize_control()?;
	let raw = SwarmControl::execute_json(payload).await.kept()?;
	let convoy: Convoy =
		serde_json::from_value(raw).context("show did not return complete Convoy JSON")?;
	serde_json::to_value(evidence_report(&convoy, spec.as_ref())?)
		.context("cannot encode evidence report")
}

fn print_json(value: &Value) {
	refinery_base::out::print(&format!(
		"{}\n",
		serde_json::to_string_pretty(value)
			.unwrap_or_else(|_| json!({"error":"serialization failed"}).to_string())
	));
}

fn json_error(error: &str) -> ExitCode {
	eprintln!("{}", json!({"error": error}));
	ExitCode::FAILURE
}

fn run_async(command: &str, args: &[String]) -> Result<Value, Error> {
	runtime()?.block_on(async {
		match command {
			"create" => create(&args[1]).await,
			"evidence" => evidence(args).await,
			_ => Err(format!("unsupported async ProofPatch action: {command}").into()),
		}
	})
}

/// Entry point for the local-first ProofPatch CLI.
pub fn run_proofpatch_cli(args: &[String]) -> ExitCode {
	refinery_catalog::arm_mounting();
	let Some(command) = args.first() else {
		print_json(&usage());
		return ExitCode::SUCCESS;
	};
	if command == "--help" || command == "help" {
		print_json(&usage());
		return ExitCode::SUCCESS;
	}
	match command.as_str() {
		"compile" if args.len() == 2 => {
			match load_spec(&args[1]).and_then(|spec| compile_change_spec(&spec, false)) {
				Ok(payload) => {
					print_json(&payload);
					ExitCode::SUCCESS
				}
				Err(error) => json_error(&error.to_string()),
			}
		}
		"bench" if args.len() == 2 => match run_contract_bench(&args[1]) {
			Ok(report) => {
				let passed = report.passed;
				match serde_json::to_value(report) {
					Ok(value) => print_json(&value),
					Err(error) => {
						return json_error(&format!(
							"cannot encode benchmark report: {error}"
						));
					}
				}
				if passed {
					ExitCode::SUCCESS
				} else {
					ExitCode::FAILURE
				}
			}
			Err(error) => json_error(&error.to_string()),
		},
		"create" if args.len() == 2 => match run_async(command, args) {
			Ok(value) => {
				print_json(&value);
				ExitCode::SUCCESS
			}
			Err(error) => json_error(&error.to_string()),
		},
		"evidence" if (2..=4).contains(&args.len()) => match run_async(command, args) {
			Ok(value) => {
				print_json(&value);
				ExitCode::SUCCESS
			}
			Err(error) => json_error(&error.to_string()),
		},
		_ => json_error(&format!(
			"unknown or malformed proofpatch command; see `proofpatch --help`: {command}"
		)),
	}
}
