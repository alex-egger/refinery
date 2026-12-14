#![forbid(unsafe_code)]

//! Interactive agent event loop coordinating user input, streaming turns, verification gates, and the TUI.
//!
//! Submodules:
//! - `commands`: Slash/ex-command dispatch (`/help`, `/v`, `/model`, `/tools`, `/s`, `/c`, `/clear`, `/q`)
//!   and turn-boundary-safe history compaction.
//! - `turn`: Streaming multi-turn state machine bridging `rig` events into live TUI previews
//!   and permanent terminal scrollback.
//! - `context`: Context-window watermark enforcement before each turn.
//! - `events`: Background subagent and swarm job event rendering/accounting.
//! - `session`: Shared slash-outcome, prompt-dispatch, and session-note helpers.
//! - `verification`: Unverified build-edit gate and follow-up prompt.
//! - `mentions`: `@path` in a prompt as the model reads it, and the `$` shell line.
//!
//! The loop's own code lives in `boot` and `event_loop`, with the helpers it reaches in
//! `turns`, `workbench_sync`, `dispatch`, `submit`, `poll`, `notify`, and `draw`. A tab's
//! conversation is kept in the memory file by `conversation`, and `resume` takes one up again.

mod boot;
mod commands;
mod completion_feed;
mod context;
pub mod context_estimate;
mod conversation;
mod dispatch;
mod draw;
mod event_loop;
mod events;
mod host_facts;
mod mentions;
mod mode;
mod notify;
mod poll;
mod resume;
mod session;
mod submit;
mod swarm_commands;
mod swarm_jobs;
mod turn;
mod turns;
mod verification;
mod workbench_sync;

use rig::{Agent, tool::server::ToolServerHandle};

use refinery_base::ModelSpec;
use refinery_base::dotenv::{Env, Provider};
use refinery_base::swarm_config_snapshot;
use refinery_budget::{BudgetEnforcementHook, ENGINE_HARD_MAX_TURNS};
use refinery_catalog::ToolRegistry;
use refinery_memory::LedgerHook;
use refinery_models::{
	local::LocalServer,
	model::{RunKind, builder, client},
};
use refinery_swarm::{orchestrator_system_prompt, persistence::RecoveryReport};
use refinery_tools::permissions::PermissionHook;
use refinery_tools::workspace::workspace_root;

/// Embedded system prompt guiding the agent's behavior and tool workflow.
pub(crate) static SYSTEM_PROMPT: &str = include_str!("../system.md");
/// The short one, for the model on this machine: seven tools, eight with a vision model beside
/// it, and the rule that a tool result is answered, not asked for again.
pub(crate) static LOCAL_SYSTEM_PROMPT: &str = include_str!("../local_system.md");

/// Construct a configured orchestrator [`rig::Agent`] wired to active-session budget enforcement
/// and to the user's permissions, so that a tool call in this session asks before it runs.
fn build_agent(
	env: &Env,
	model_spec: &ModelSpec,
	system_prompt: &str,
	tool_server: ToolServerHandle,
) -> Agent {
	let model = client(env, model_spec);
	let run = RunKind::root();

	builder(env, model, system_prompt, tool_server.clone())
		.default_max_turns(ENGINE_HARD_MAX_TURNS)
		.add_hook(
			BudgetEnforcementHook::orchestrator_active_session_for_model(model_spec.clone()),
		)
		.add_hook(
			PermissionHook::new(tool_server)
				// The names the connected servers advertise, so a call of theirs never takes a
				// class from the native table, and a colliding name asks as a write.
				.with_server_tools(refinery_mcp::root_exposed_mcp_tool_names(
					&refinery_mcp::root_mcp_exposure(),
				))
				.with_line("image_gen", |args| {
					refinery_image::approval("image_gen", args)
				}),
		)
		.add_hook(LedgerHook::with_kind(run.agent, run.kind, model_spec))
		.build()
}

/// Compose the orchestrator prompt from an explicit snapshot. Shared by startup, MCP schema
/// rebuilds, and `/model` switches so no path can drop the base or conditional Mayor contract.
fn compose_orchestrator_prompt(swarm: &refinery_base::SwarmConfig) -> String {
	orchestrator_system_prompt(SYSTEM_PROMPT, swarm)
}

/// Read the live global snapshot at rebuild time: runtime `config mode` changes must survive
/// even when the startup `Env` is stale.
fn live_orchestrator_prompt() -> String {
	compose_orchestrator_prompt(&swarm_config_snapshot())
}

/// What the model is told before anything else. The model on this machine gets the short
/// contract: it cannot hold the full one and its tools at once. Any other model gets the full
/// one, minus the part about git when the repository-backed tools are withheld.
fn session_prompt(env: &Env) -> String {
	session_prompt_for(
		env,
		refinery_tools::workspace::repo::git_backed_features_available(),
	)
}

/// What goes at the end of the prompt when the workspace is not inside a git repository.
const NO_GIT_SECTION: &str = "\n\n---\n# No git repository\nThis directory is not inside a git repository. `delegate_task`, `swarm_orchestrate` and `commit_host_patch` are not available here, and neither are convoys and the Refinery. Work with the file and shell tools directly.";

/// What goes at the end of the prompt when the session runs degraded: the workspace is a git
/// repository, but its convoy state could not be opened at start, so this session runs without
/// the same features. A section of its own, so the model does not call this directory a
/// non-repository when it is one.
const DEGRADED_SESSION_SECTION: &str = "\n\n---\n# Convoys off this session\nThe workspace is a git repository, but its convoy state could not be opened at start, so this session runs without `delegate_task`, `swarm_orchestrate` and `commit_host_patch`, and without convoys and the Refinery. Work with the file and shell tools directly.";

/// Which of the two sections names this session's way of running without the repository's
/// features. One choice for both, so the prompt cannot drift from the tools actually offered.
fn withheld_tools_section() -> &'static str {
	if refinery_tools::workspace::repo::session_degraded().is_some() {
		DEGRADED_SESSION_SECTION
	} else {
		NO_GIT_SECTION
	}
}

/// What the model on this machine is told of `image_read`, put with its other tools. The vision
/// model that reads the picture is fetched on the first call.
const LOCAL_SEEING: &str = "- `image_read`: say what is in a picture of the workspace: a photo, a screenshot, a diagram. `file` is the picture and `question` says what to look at. Use it whenever the user asks what an image file shows: it is the only way to see a picture that exists, and `image_gen` draws a new one. What it says is a small model's reading of the picture, and can be wrong.";

/// The short prompt, with the line about the tool that reads a picture. The vision model that
/// reads it is fetched on the first call, so the line is the same whichever models are here.
fn local_prompt() -> String {
	let prompt = LOCAL_SYSTEM_PROMPT.to_string();
	// The line goes with the other tools, before the paragraph that follows them.
	match prompt.find("\n\nA tool's result arrives") {
		Some(at) => format!("{}\n{}{}", &prompt[..at], LOCAL_SEEING, &prompt[at..]),
		None => prompt,
	}
}

/// The same, with the question of the workspace answered.
fn session_prompt_for(env: &Env, git: bool) -> String {
	if env.provider == Provider::Local {
		return local_prompt();
	}
	let mut prompt = live_orchestrator_prompt();
	// The skills installed for this workspace, and the ones loaded this run.
	prompt.push_str(&refinery_skills::prompt_section(&workspace_root()));
	if !git {
		prompt.push_str(withheld_tools_section());
	}
	prompt
}

/// Every agent rebuild goes through this one composition path.
pub(crate) fn build_with_live_prompt(
	env: &Env,
	model: &ModelSpec,
	registry: &ToolRegistry,
) -> Agent {
	build_agent(env, model, &session_prompt(env), registry.server.clone())
}

/// Top-level runtime harness owning the configured [`rig::Agent`] and ToolRegistry.
pub struct AgentLoop {
	env: Env,
	/// Concise startup report from durable Convoy state recovery (shown once in the TUI).
	recovery_report: Option<RecoveryReport>,
	active_model: ModelSpec,
	agent: Agent,
	registry: ToolRegistry,
	/// The model server this session started, stopped when the session ends.
	local_server: Option<LocalServer>,
}

impl Drop for AgentLoop {
	fn drop(&mut self) {
		// A session that ends on an error goes by no tail that stops the vision model's server
		// in order; this ends it on the way out, wherever the session ends.
		refinery_image::vision::let_go();
	}
}

#[cfg(test)]
mod tests;

/// What every shipped prompt may name: a tool its reader is given. The prompts and the packs
/// change apart, and this holds them together.
#[cfg(test)]
mod prompt_invariant;
/// The same for the built-in methods, and for a method that sends its reader into another.
#[cfg(test)]
mod skill_invariant;
