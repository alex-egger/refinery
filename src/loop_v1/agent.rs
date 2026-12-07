//! Interactive agent event loop coordinating user input, streaming turns, verification gates, and the TUI.
//!
//! Submodules:
//! - [`commands`]: Slash/ex-command dispatch (`/help`, `/v`, `/model`, `/tools`, `/s`, `/c`, `/clear`, `/q`)
//!   and turn-boundary-safe history compaction.
//! - [`turn`]: Streaming multi-turn state machine bridging `rig` events into live TUI previews
//!   and permanent terminal scrollback.
//! - [`context`]: Context-window watermark enforcement before each turn.
//! - [`events`]: Background subagent and swarm job event rendering/accounting.
//! - [`session`]: Shared slash-outcome, prompt-dispatch, and session-note helpers.
//! - [`verification`]: Unverified build-edit gate and follow-up prompt.
//!
//! The loop's own code lives in [`boot`] and [`event_loop`], with the helpers it reaches in
//! [`turns`], [`workbench_sync`], [`dispatch`], [`submit`], [`poll`], [`notify`], and [`draw`].

mod boot;
mod commands;
mod completion_feed;
mod context;
pub(crate) mod context_estimate;
mod dispatch;
mod draw;
mod event_loop;
mod events;
mod notify;
mod poll;
pub(crate) mod prune;
mod session;
mod submit;
mod swarm_commands;
mod swarm_jobs;
mod turn;
mod turns;
mod verification;
mod workbench_sync;

use rig::Agent;

use crate::loop_v1::{
	LOCAL_SYSTEM_PROMPT, SYSTEM_PROMPT,
	catalog::ToolRegistry,
	dotenv::{Env, Provider},
	local::LocalServer,
	model::{ModelSpec, build_agent},
	swarm::{
		orchestrator_system_prompt, persistence::RecoveryReport, swarm_config_snapshot,
		worktree::workspace_is_git_repo,
	},
	tools::workspace::workspace_root,
};

/// Compose the orchestrator prompt from an explicit snapshot. Shared by startup, MCP schema
/// rebuilds, and `/model` switches so no path can drop the base or conditional Mayor contract.
fn compose_orchestrator_prompt(swarm: &crate::loop_v1::swarm::SwarmConfig) -> String {
	orchestrator_system_prompt(SYSTEM_PROMPT, swarm)
}

/// Read the live global snapshot at rebuild time: runtime `config mode` changes must survive
/// even when the startup `Env` is stale.
fn live_orchestrator_prompt() -> String {
	compose_orchestrator_prompt(&swarm_config_snapshot())
}

/// What the model is told before anything else. The model on this machine gets the short
/// contract: it cannot hold the full one and its tools at once. Any other model gets the full
/// one, minus the part about git when there is none.
fn session_prompt(env: &Env) -> String {
	session_prompt_for(env, workspace_is_git_repo())
}

/// What goes at the end of the prompt when the workspace is not inside a git repository.
const NO_GIT_SECTION: &str = "\n\n---\n# No git repository\nThis directory is not inside a git repository. `delegate_task`, `swarm_orchestrate` and `commit_host_patch` are not available here, and neither are convoys and the Refinery. Work with the file and shell tools directly.";

/// The same, with the question of the workspace answered.
/// What the model on this machine is told of `image_read`, put with its other tools where a
/// vision model is beside it to read the picture.
const LOCAL_SEEING: &str = "- `image_read`: say what is in a picture of the workspace: a photo, a screenshot, a diagram. `file` is the picture and `question` says what to look at. Use it whenever the user asks about an image file. What it says is a small model's reading of the picture, and can be wrong.";

/// The short prompt, with the tool that reads a picture where there is a vision model to read it.
fn local_prompt() -> String {
	local_prompt_for(crate::loop_v1::models::vision_here())
}

fn local_prompt_for(vision_here: bool) -> String {
	let prompt = LOCAL_SYSTEM_PROMPT.to_string();
	if !vision_here {
		return prompt;
	}
	// The line goes with the other tools, before the paragraph that follows them.
	match prompt.find("\n\nA tool's result arrives") {
		Some(at) => format!("{}\n{}{}", &prompt[..at], LOCAL_SEEING, &prompt[at..]),
		None => prompt,
	}
}

fn session_prompt_for(env: &Env, git: bool) -> String {
	if env.provider == Provider::Local {
		return local_prompt();
	}
	let mut prompt = live_orchestrator_prompt();
	// The skills installed for this workspace, and the ones loaded this run.
	prompt.push_str(&crate::loop_v1::skills::prompt_section(&workspace_root()));
	if !git {
		prompt.push_str(NO_GIT_SECTION);
	}
	prompt
}

/// Every agent rebuild goes through this one composition path.
pub(super) fn build_with_live_prompt(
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
		crate::loop_v1::vision::let_go();
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn the_model_on_this_machine_is_told_of_image_read_only_with_a_vision_model_beside_it() {
		// No vision model: the prompt as it is written.
		assert_eq!(local_prompt_for(false), LOCAL_SYSTEM_PROMPT);
		// With one, a line goes with the other tools, and nothing else moves.
		let after = "\n\nA tool's result arrives";
		let (tools, rest) = LOCAL_SYSTEM_PROMPT
			.split_once(after)
			.expect("the prompt's shape");
		assert_eq!(
			local_prompt_for(true),
			format!("{tools}\n{LOCAL_SEEING}{after}{rest}")
		);
	}
	use super::{
		LOCAL_SEEING, LOCAL_SYSTEM_PROMPT, NO_GIT_SECTION, SYSTEM_PROMPT,
		compose_orchestrator_prompt, local_prompt_for, session_prompt_for,
	};
	use crate::loop_v1::{
		catalog::native_count,
		dotenv::Env,
		swarm::{MAYOR_SYSTEM_PROMPT, OrchestratorMode, SwarmConfig},
	};

	#[test]
	fn the_model_on_this_machine_gets_the_short_prompt_and_no_git_gets_a_note() {
		let local = Env::from_toml_str("provider = \"local\"").unwrap();
		assert_eq!(session_prompt_for(&local, true), LOCAL_SYSTEM_PROMPT);
		assert_eq!(session_prompt_for(&local, false), LOCAL_SYSTEM_PROMPT);

		let cloud = Env::from_toml_str("personal = \"sk-ok\"").unwrap();
		let with_git = session_prompt_for(&cloud, true);
		assert!(with_git.contains(SYSTEM_PROMPT));
		assert!(!with_git.contains("No git repository"));
		let without_git = session_prompt_for(&cloud, false);
		assert!(without_git.starts_with(&with_git));
		assert!(without_git.ends_with(NO_GIT_SECTION));
	}

	#[test]
	fn the_card_counts_the_native_tools_a_model_can_call() {
		let names: Vec<String> = ["read_file", "write_file", "mcp__x__y", "grep"]
			.iter()
			.map(|name| name.to_string())
			.collect();
		assert_eq!(native_count(&names), 3);
		assert_eq!(native_count(&[]), 0);
	}

	#[test]
	fn rebuild_prompt_composition_keeps_both_contracts_in_every_mode() {
		// Pure composition: no global config writes, so this cannot race other tests.
		for mode in [OrchestratorMode::Standard, OrchestratorMode::Mayor] {
			let prompt = compose_orchestrator_prompt(&SwarmConfig {
				mode,
				..SwarmConfig::default()
			});
			assert!(
				prompt.contains(SYSTEM_PROMPT),
				"base contract lost in {mode:?}"
			);
			assert!(
				prompt.contains("# Conditional Mayor / Meta-Orchestrator Contract"),
				"conditional contract lost in {mode:?}"
			);
			assert!(
				prompt.contains(MAYOR_SYSTEM_PROMPT),
				"Mayor rules lost in {mode:?}"
			);
			assert!(prompt.contains(&format!("Startup mode: `{}`", mode.as_str())));
		}
	}
}
