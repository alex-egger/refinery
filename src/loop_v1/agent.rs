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

/// What the model on this machine is told of `image_read`, put with its other tools where a
/// vision model is beside it to read the picture.
const LOCAL_SEEING: &str = "- `image_read`: say what is in a picture of the workspace: a photo, a screenshot, a diagram. `file` is the picture and `question` says what to look at. Use it whenever the user asks what an image file shows: it is the only way to see a picture that exists, and `image_gen` draws a new one. What it says is a small model's reading of the picture, and can be wrong.";

/// What the model on this machine is told of pictures where no vision model is beside it. Asked
/// what a picture shows, it reached for `image_gen`, drew one, and told the user that was the
/// picture: the one answer about a file that must never be made up.
const LOCAL_BLIND: &str = "- You have no tool that reads a picture: `image_gen` draws a new one, and never shows you one that exists. When the user asks what an image shows, do not call a tool: say in one sentence that you cannot see it here, and that `/models install lfm2.5-vl-450m` puts a vision model beside you. Never say what a picture shows.";

/// The short prompt, with the line about pictures that fits the models on this machine.
fn local_prompt() -> String {
	local_prompt_for(crate::loop_v1::models::vision_here())
}

fn local_prompt_for(vision_here: bool) -> String {
	let prompt = LOCAL_SYSTEM_PROMPT.to_string();
	let line = if vision_here {
		LOCAL_SEEING
	} else {
		LOCAL_BLIND
	};
	// The line goes with the other tools, before the paragraph that follows them.
	match prompt.find("\n\nA tool's result arrives") {
		Some(at) => format!("{}\n{}{}", &prompt[..at], line, &prompt[at..]),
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
	fn the_model_on_this_machine_is_told_of_pictures_the_way_its_tools_are() {
		let after = "\n\nA tool's result arrives";
		let (tools, rest) = LOCAL_SYSTEM_PROMPT
			.split_once(after)
			.expect("the prompt's shape");
		// With a vision model beside it, the tool that reads a picture goes with the other tools.
		assert_eq!(
			local_prompt_for(true),
			format!("{tools}\n{LOCAL_SEEING}{after}{rest}")
		);
		// Without one, a line goes in the same place that says it cannot see a picture.
		assert_eq!(
			local_prompt_for(false),
			format!("{tools}\n{LOCAL_BLIND}{after}{rest}")
		);
	}
	use super::{
		LOCAL_BLIND, LOCAL_SEEING, LOCAL_SYSTEM_PROMPT, NO_GIT_SECTION, SYSTEM_PROMPT,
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
		// The short contract, with its line about pictures; no git note on this one.
		assert_eq!(session_prompt_for(&local, true), local_prompt_for(false));
		assert_eq!(session_prompt_for(&local, false), local_prompt_for(false));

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
