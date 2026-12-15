//! Building the loop from the environment: budget, MCP servers, memory, and the first agent.

use tokio::sync::mpsc;

use refinery_base::update_swarm_config;
use refinery_base::{
	Result,
	dotenv::{Env, Provider},
};
use refinery_budget::GLOBAL_BUDGET;
use refinery_catalog::ToolRegistry;
use refinery_mcp::McpBootEvent;
use refinery_models::{local::LocalServer, models};
use refinery_swarm::{
	persistence::{self, RecoveryReport},
	worktree::workspace_is_git_repo,
};

use super::{AgentLoop, build_with_live_prompt, host_facts};

impl AgentLoop {
	/// Initialize Convoy persistence from the workspace without running the full TUI.
	#[allow(private_interfaces)]
	pub fn initialize_from_workspace() -> Result<RecoveryReport> {
		#[cfg(test)]
		{
			let report = persistence::initialize_from_workspace().unwrap_or_default();
			if let Ok(env) = Env::new() {
				GLOBAL_BUDGET.replace_config(env.budget.clone());
				update_swarm_config(|config| *config = env.swarm.clone());
			}
			Ok(report)
		}
		#[cfg(not(test))]
		{
			// Outside a git repository there is no convoy state to recover. Convoys, worktrees and
			// the Refinery are off for the session; the tools that need them are not offered.
			let recovery_report = if workspace_is_git_repo() {
				persistence::initialize_from_workspace().map_err(|e| {
					refinery_base::Error::from(format!(
						"convoy persistence initialization failed: {e}. Fix the snapshot/lock issue before launching workers."
					))
				})?
			} else {
				RecoveryReport::default()
			};
			if let Ok(env) = Env::new() {
				GLOBAL_BUDGET.replace_config(env.budget.clone());
				update_swarm_config(|config| *config = env.swarm.clone());
			}
			Ok(recovery_report)
		}
	}

	pub(super) async fn from_env(
		env: Env,
		progress_tx: Option<mpsc::UnboundedSender<McpBootEvent>>,
	) -> Result<Self> {
		// Where the terminal asks for the subagents that run and the game a tab waits on.
		host_facts::install();
		GLOBAL_BUDGET.replace_config(env.budget.clone());
		// Whether the memory file is kept, read once from the configuration.
		refinery_memory::configure(&env);
		// What an image can be drawn with: read before the model is told which tools it has.
		refinery_image::configure(&env);
		// The keys the lookups can use, named and never printed.
		refinery_base::keys::configure(&env);
		// What a picture of the workspace is asked of: read once, the way the keys are.
		refinery_image::read::configure(&env);
		// With no provider key the model on this machine serves the session. Starting it can take
		// a while the first time, so it happens under the splash.
		let local_server = match env.provider {
			Provider::Local => {
				// Which chat model answers is the user's to say. This session runs on it from
				// here, and `/models remove` keeps it while it does.
				models::serving(models::answering());
				Some(LocalServer::start_chat(&models::chat_file()?).await?)
			}
			_ => None,
		};
		// Before any worker can launch: an unattended run refuses a corrupt snapshot or a repo
		// another harness process holds (`initialize_from_workspace`), and an interactive
		// session degrades instead — convoys, worktrees and the Refinery off the way they are
		// outside a repository, the reason on the opening cards, nothing written.
		let git = workspace_is_git_repo();
		let recovery_report = if git {
			persistence::initialize_from_workspace_degraded()
		} else {
			RecoveryReport::default()
		};
		// The grants this workspace keeps are read into the rules before the first tool asks. A
		// file that cannot be parsed is refused — nothing from it is applied — and named on the
		// first prompt, so the session goes on without it rather than failing.
		let _ = refinery_tools::permissions::load();
		update_swarm_config(|config| *config = env.swarm.clone());
		refinery_compaction::GLOBAL_COMPACTION.replace(env.compaction.clone());
		// A server of the workspace's own configuration waits for the user's ok before its
		// first start in this run, in either MCP mode; the hub reads this where it would spawn,
		// and the opening cards ask for it by name.
		refinery_mcp::hold::install(env.effective_mcp_servers());
		let registry = if env.mcp.lazy {
			ToolRegistry::new_lazy(env.effective_mcp_servers())
		} else {
			ToolRegistry::new_with_progress(env.effective_mcp_servers(), progress_tx).await?
		};
		let root_mcp = &env.swarm.root_mcp_exposure;
		if !env.mcp.lazy && !root_mcp.is_empty() {
			refinery_mcp::validate_root_mcp_selectors(root_mcp)?;
		}
		refinery_mcp::set_root_mcp_exposure(root_mcp.clone());
		let active_model = env.model.clone();
		let agent = build_with_live_prompt(&env, &active_model, &registry);

		Ok(Self {
			env,
			recovery_report: git.then_some(recovery_report),
			active_model,
			agent,
			registry,
			local_server,
		})
	}

	/// The other way: stop servers and rebuild the agent without their tools.
	pub(super) async fn off_mcp(&mut self, target: &str) -> Result<String> {
		let summary = self.registry.forget_mcp(target).await?;
		let root_mcp = &self.env.swarm.root_mcp_exposure;
		if !root_mcp.is_empty() {
			refinery_mcp::validate_root_mcp_selectors(root_mcp).map_err(|error| {
				format!("{error}; run /mcp on * after configuring the missing server")
			})?;
		}
		self.registry.rebuild_root_server();
		self.agent = build_with_live_prompt(&self.env, &self.active_model, &self.registry);
		let mut line = format!("stopped {}", summary.stopped.join(", "));
		if !summary.stalled.is_empty() {
			line.push_str(&format!(
				"; did not close in time: {}",
				summary.stalled.join(", ")
			));
		}
		Ok(line)
	}

	pub(super) async fn discover_mcp(&mut self, target: &str) -> Result<String> {
		let summary = self.registry.discover_mcp(target).await?;
		let root_mcp = &self.env.swarm.root_mcp_exposure;
		if !root_mcp.is_empty() {
			refinery_mcp::validate_root_mcp_selectors(root_mcp).map_err(|error| {
				format!("{error}; run /mcp discover * after configuring the missing server")
			})?;
		}
		self.registry.rebuild_root_server();
		self.agent = build_with_live_prompt(&self.env, &self.active_model, &self.registry);
		let mut line = format!(
			"attempted {} server(s) · connected {} · discovered {} tool schema(s)",
			summary.attempted, summary.connected, summary.tools
		);
		// A server still held was not attempted: say what waits, so `/mcp on *` does not look
		// like it forgot one.
		let held = refinery_mcp::hold::held();
		if !held.is_empty() {
			let names = held
				.iter()
				.map(|spec| spec.name.to_string())
				.collect::<Vec<_>>()
				.join(", ");
			line.push_str(&format!(
				"; held for your ok: {names} (/mcp allow [server|*])"
			));
		}
		Ok(line)
	}

	/// The user allowed a held server for this run: take it out of the held set, then connect it
	/// the way `/mcp on` does.
	pub(super) async fn allow_mcp(&mut self, target: &str) -> Result<String> {
		let allowed = refinery_mcp::hold::allow(target);
		if allowed.is_empty() {
			return Ok(format!(
				"nothing is held for '{target}'; /mcp lists what is off"
			));
		}
		let names = allowed
			.iter()
			.map(|spec| spec.name.to_string())
			.collect::<Vec<_>>()
			.join(", ");
		let summary = self.discover_mcp(target).await?;
		Ok(format!("allowed for this run: {names} · {summary}"))
	}
}
