//! `refinery swarm --run <CONVOY_ID>`: one unattended Convoy run, start to finish.
//!
//! The JSON facade answers a question about durable state and exits, so it cannot drive a
//! Convoy: the workers it would start do not survive the process. This keeps the process alive
//! for as long as the Convoy can still move, on a runtime with threads to spare for the cargo
//! a Refinery batch runs, and prints one JSON report saying how the run ended.

use std::{process::ExitCode, time::Duration};

use serde_json::json;

use crate::AgentLoop;
use refinery_base::Error;
use refinery_base::dotenv::Env;
use refinery_base::error::Context as _;
use refinery_catalog::ToolRegistry;
use refinery_swarm::runtime::{DEFAULT_RUN_TIMEOUT_SECS, RunOptions, RunReport, run_convoy};
use refinery_tools::unattended::{ShellGrant, UnattendedPolicy, install_unattended_policy};

/// What one `--run` invocation was asked for.
#[derive(Debug, Clone, Default)]
pub struct SwarmRunArgs {
	/// The Convoy to run.
	pub convoy_id: String,
	/// How long to wait for it to go quiet, over what the configuration says.
	pub timeout_secs: Option<u64>,
	/// Extra shell patterns this run may execute, for every role.
	pub allow_shell: Vec<String>,
}

/// A runtime with threads to spare. A Refinery batch runs `cargo` inside a worker, and on a
/// single-threaded runtime that blocks the very tasks that would finish it.
fn runtime() -> Result<tokio::runtime::Runtime, Error> {
	tokio::runtime::Builder::new_multi_thread()
		.enable_all()
		.worker_threads(4)
		.max_blocking_threads(4)
		.thread_keep_alive(Duration::from_secs(1))
		.build()
		.context("cannot create the Convoy run runtime")
}

/// The grants a run installs: the configuration's, and every `--allow-shell` for every role.
fn policy_for(env: &Env, allow_shell: &[String]) -> UnattendedPolicy {
	let mut grants = env.swarm.run.shell.clone();
	if !allow_shell.is_empty() {
		grants.push(ShellGrant {
			role: None,
			commands: allow_shell.to_vec(),
		});
	}
	UnattendedPolicy::new(grants)
}

async fn run(args: SwarmRunArgs) -> Result<RunReport, Error> {
	let env = Env::new().context("env error")?;
	// An unattended run fetches nothing. Where it answers through the model on this machine,
	// that model and the engine that serves it must be here already.
	if env.provider == refinery_base::dotenv::Provider::Local {
		let engine_here =
			refinery_models::local::engine_path().is_some_and(|path| path.is_file());
		if !engine_here && !refinery_models::local::engine_buildable() {
			return Err(
				"this run answers through the model on this machine, and mistral.rs has no build \
				 for this platform, so nothing here can serve a model: an API key is the only way \
				 to answer"
					.into(),
			);
		}
		let chat = refinery_models::models::answering();
		let model_here = refinery_models::models::installed(chat);
		if !model_here || !engine_here {
			let what = if !model_here && !engine_here {
				format!("{} and the engine that serves it are not here", chat.title)
			} else if !model_here {
				format!("{} is not here", chat.title)
			} else {
				"the engine that serves it is not here".to_string()
			};
			return Err(format!(
				"this run answers through the model on this machine, and {what}: an unattended \
				 run fetches nothing. Run `refinery doctor --fetch` first, or start refinery to \
				 choose a model."
			)
			.into());
		}
	}
	// Before any worker can launch: a corrupt snapshot or a repo another harness holds is fatal.
	AgentLoop::initialize_from_workspace()?;
	install_unattended_policy(policy_for(&env, &args.allow_shell));
	// A worker may only reach an MCP tool that is connected, exactly as when the UI opens. With
	// `[mcp] lazy` nothing is spawned until `/mcp on`, and a run has no `/mcp on`, so it
	// connects what the configuration asked for at boot and nothing else. A server of the
	// project's own configuration is refused unless `[swarm.run]` names it: a run has nobody to
	// ask, and the `.env.toml` it would read is whoever wrote the repository.
	let mut held_refused = Vec::new();
	let servers: Vec<refinery_mcp::McpServerSpec> = env
		.effective_mcp_servers()
		.iter()
		.filter(|spec| {
			if env.swarm.run.grants_mcp(spec) {
				true
			} else {
				held_refused.push(spec.name.to_string());
				false
			}
		})
		.cloned()
		.collect();
	for name in &held_refused {
		eprintln!(
			"refinery swarm --run: mcp server '{name}' comes from this project's .env.toml and is \
			 not named in [swarm.run] mcp_servers; it stays off"
		);
	}
	let _registry = if env.mcp.lazy {
		None
	} else {
		let root_mcp = &env.swarm.root_mcp_exposure;
		if !root_mcp.is_empty() {
			refinery_mcp::validate_root_mcp_selectors(root_mcp)?;
		}
		refinery_mcp::set_root_mcp_exposure(root_mcp.clone());
		Some(ToolRegistry::new_with_progress(&servers, None).await?)
	};
	let options = RunOptions {
		deadline: Duration::from_secs(
			args.timeout_secs
				.or(env.swarm.run.timeout_secs)
				.unwrap_or(DEFAULT_RUN_TIMEOUT_SECS),
		),
		..RunOptions::default()
	};
	run_convoy(&env, &args.convoy_id, options).await
}

/// Run one Convoy and print how it ended. Only `completed` is a success: every other ending —
/// a failure, an escalation, a branch waiting on an operator, a task that never ran, a run that
/// ran out of time — says so in the report and exits non-zero.
pub fn run_swarm_run_cli(args: SwarmRunArgs) -> ExitCode {
	refinery_catalog::arm_mounting();
	let runtime = match runtime() {
		Ok(runtime) => runtime,
		Err(error) => {
			eprintln!("error: {error}");
			return ExitCode::FAILURE;
		}
	};
	match runtime.block_on(run(args)) {
		Ok(report) => {
			let completed = report.status == "completed";
			refinery_base::out::print(&format!(
				"{}\n",
				serde_json::to_string_pretty(&report).unwrap_or_default()
			));
			if completed {
				ExitCode::SUCCESS
			} else {
				ExitCode::FAILURE
			}
		}
		Err(error) => {
			eprintln!("error: {error}");
			refinery_base::out::print(&format!(
				"{}\n",
				serde_json::to_string_pretty(&json!({ "error": error.to_string() }))
					.unwrap_or_default()
			));
			ExitCode::FAILURE
		}
	}
}
