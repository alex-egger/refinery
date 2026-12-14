//! Core swarm types: orchestrator mode, role taxonomy, runtime configuration, and depth limits.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::specialists::{
	for_each_specialist, swarm_role_aliases, swarm_role_as_str, swarm_role_default_max_turns,
	swarm_role_default_model, swarm_role_enum,
};
#[cfg(any(test, feature = "test-support"))]
use super::specialists::{swarm_role_every, swarm_role_is_specialist};
use crate::{
	Error, ModelSpec,
	mcp::spec::{McpOrigin, McpServerSpec},
};

/// Default maximum swarm hierarchy depth:
/// Depth 0 (Mayor) -> Depth 1 (Rig Lead) -> Depth 2 (Convoy Lead) -> Depth 3..4 (Polecats / Scouts).
pub(crate) const DEFAULT_MAX_SWARM_DEPTH: usize = 4;

/// Hard safety ceiling on nested swarm depth to prevent runaway recursive agent explosions.
pub const MAX_SWARM_DEPTH_CEILING: usize = 8;

/// Top-level orchestrator operating discipline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrchestratorMode {
	/// Hybrid single-agent + optional subagent delegation (all workspace & MCP tools available).
	#[default]
	Standard,
	/// Gas Town Mayor mode: direct write/Cargo mutation tools are stripped; the Mayor leads
	/// exclusively via surgical read tools, Rigs, Convoys, Formulas, and Polecat swarms.
	Mayor,
}

impl OrchestratorMode {
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Standard => "standard",
			Self::Mayor => "mayor",
		}
	}

	pub fn parse(raw: &str) -> Option<Self> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"standard" | "default" | "solo" | "hybrid" | "off" => Some(Self::Standard),
			"mayor" | "swarm" | "warlord" | "meta" | "on" => Some(Self::Mayor),
			_ => None,
		}
	}
}

// The whole role enum, generated from the one specialist list: the four core roles below keep
// their tier docs, and every specialist arrives from `super::specialists`.
for_each_specialist!(swarm_role_enum,
{
	/// Read-only reconnaissance scout (leaf tier).
	Research,
	/// Isolated Git-worktree code implementation & local check worker (leaf tier; alias `engineer`).
	Polecat,
	/// Mid-tier wave orchestrator: reads code, decomposes into atomic Git-worktree task Convoys, spawns Polecats/Scouts.
	ConvoyLead,
	/// High-tier epic orchestrator: decomposes Rigs into Convoys and manages Convoy Leads.
	RigLead,
});

impl SwarmRole {
	/// Every name a role answers to, in the order the schemas list them: a canonical name,
	/// then its aliases. One table, so that a parser, a schema and a refusal cannot disagree.
	pub const ALIASES: &'static [(&'static str, Self)] = for_each_specialist!(swarm_role_aliases,
		{
			("research", Self::Research),
			("polecat", Self::Polecat),
			("engineer", Self::Polecat),
			("worker", Self::Polecat),
			("impl", Self::Polecat),
			("convoy_lead", Self::ConvoyLead),
			("convoy-lead", Self::ConvoyLead),
			("lead", Self::ConvoyLead),
			("planner", Self::ConvoyLead),
			("rig_lead", Self::RigLead),
			("rig-lead", Self::RigLead),
			("epic_lead", Self::RigLead),
			("architect", Self::RigLead),
		}
	);

	/// Every role, in the order the schemas list them. For the tests that walk them all.
	#[cfg(any(test, feature = "test-support"))]
	pub const EVERY: &'static [Self] = for_each_specialist!(swarm_role_every,
		{
			Self::Research,
			Self::Polecat,
			Self::ConvoyLead,
			Self::RigLead,
		}
	);

	/// The role a name answers to. A name that is not a table's is the Scout's.
	pub fn parse(raw: &str) -> Self {
		let name = raw.trim().to_ascii_lowercase();
		Self::ALIASES
			.iter()
			.find(|(known, _)| *known == name)
			.map_or(Self::Research, |(_, role)| *role)
	}

	/// `true` for the read-only specialists, each of which carries a method. For the tests that
	/// walk them all.
	#[cfg(any(test, feature = "test-support"))]
	pub fn is_specialist(self) -> bool {
		for_each_specialist!(swarm_role_is_specialist, self)
	}

	pub fn as_str(self) -> &'static str {
		for_each_specialist!(swarm_role_as_str, self)
	}

	/// Returns `true` if this role mutates source files and should run in an isolated Git worktree.
	pub fn mutates_workspace(self) -> bool {
		matches!(self, Self::Polecat)
	}

	/// Returns `true` if this role is a mid-tier sub-orchestrator permitted to spawn child tasks
	/// when `current_depth < max_depth`.
	pub fn can_orchestrate(self, current_depth: usize, max_depth: usize) -> bool {
		matches!(self, Self::ConvoyLead | Self::RigLead) && current_depth < max_depth
	}

	/// Default model tier when no explicit model override is specified.
	pub fn default_model(self, cfg: &SwarmConfig) -> ModelSpec {
		for_each_specialist!(swarm_role_default_model, self, cfg)
	}

	/// Default turn budget tuned per tier so atomic Polecats stay crisp and fast.
	pub fn default_max_turns(self, fallback_subagent_turns: usize) -> usize {
		for_each_specialist!(swarm_role_default_max_turns, self, fallback_subagent_turns)
	}
}

/// Live runtime configuration for the Swarm / Gas Town engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SwarmConfig {
	pub mode: OrchestratorMode,
	/// Maximum allowed hierarchy depth (`1..=8`, default `4`).
	pub max_depth: usize,
	/// Isolate concurrent `polecat`/`engineer` runs inside `.loop-worktrees/` Git worktrees.
	pub auto_worktree: bool,
	/// Automatically run the Refinery merge queue when Convoy Polecats complete.
	pub auto_refinery: bool,
	/// Max automatic fixup retries dispatched by the Refinery before escalating to Lead/Mayor.
	pub max_refinery_retries: u32,
	/// Deterministic Witness stall/loop detection for subagents.
	pub witness_enabled: bool,
	/// Every `goal_restate_turns` turns of a worker run, the goal it was given is said again on
	/// its own, so a long run does not drift from it. `0` turns the standalone restatement off;
	/// a Witness nudge ends with the goal whatever this is.
	pub goal_restate_turns: usize,
	/// Offer the local model the swarm orchestration tools (`delegate_task`,
	/// `swarm_orchestrate`, `escalate_blocker`). Off by default: those three schemas cost
	/// roughly 3,500 tokens of context every turn a local model runs.
	pub local_orchestration: bool,
	/// Default model for mid-tier `rig_lead` and `convoy_lead` agents.
	pub lead_model: ModelSpec,
	/// Default model for leaf `polecat` and `research` workers.
	pub worker_model: ModelSpec,
	/// A model per role (`[swarm.role_models]` in a config file), named the way a task names
	/// its role. Consulted when a task names no model of its own, before the role's default, so
	/// one specialist can be sent somewhere cheaper than the tier it sits in.
	pub role_models: BTreeMap<String, ModelSpec>,
	/// MCP server/tool allowlist exposed to the Mayor in `Mayor` mode (default: `["sequential_thinking"]`).
	pub mayor_mcp_allowlist: Vec<String>,
	/// MCP server/tool ceiling exposed to workers and subagents (default: empty `[]`).
	pub worker_mcp_ceiling: Vec<String>,
	/// Optional root MCP schema exposure allowlist (default empty = legacy expose-all).
	#[serde(
		default,
		alias = "root_mcp_allowlist",
		alias = "mcp_exposure",
		alias = "mcp_allowlist"
	)]
	pub root_mcp_exposure: Vec<String>,
	/// What an unattended run may do with nobody to ask (`[swarm.run]` in a config file).
	pub run: SwarmRunConfig,
}

impl Default for SwarmConfig {
	fn default() -> Self {
		Self {
			mode: OrchestratorMode::Standard,
			max_depth: DEFAULT_MAX_SWARM_DEPTH,
			auto_worktree: true,
			auto_refinery: true,
			max_refinery_retries: 2,
			witness_enabled: true,
			goal_restate_turns: 8,
			local_orchestration: false,
			lead_model: ModelSpec::Glm,
			worker_model: ModelSpec::Cheap,
			role_models: BTreeMap::new(),
			mayor_mcp_allowlist: vec!["sequential_thinking".to_string()],
			worker_mcp_ceiling: Vec::new(),
			root_mcp_exposure: Vec::new(),
			run: SwarmRunConfig::default(),
		}
	}
}

impl SwarmConfig {
	pub fn sanitized(mut self) -> Self {
		self.max_depth = self.max_depth.clamp(1, MAX_SWARM_DEPTH_CEILING);
		self.max_refinery_retries = self.max_refinery_retries.min(5);
		// A task may name a role by any name the role table answers to, and a lookup is by the
		// canonical name, so an alias written here is put in its canonical form. Validation has
		// refused every name that is not a role's by the time this runs.
		self.role_models = self
			.role_models
			.into_iter()
			.map(|(name, model)| {
				let name = name.trim().to_ascii_lowercase();
				let canonical = SwarmRole::ALIASES
					.iter()
					.find(|(known, _)| *known == name.as_str())
					.map_or(name.as_str(), |(_, role)| role.as_str());
				(canonical.to_string(), model)
			})
			.collect();
		self
	}

	/// Refuse a `[swarm.role_models]` that names a role nothing answers to. A model name is
	/// refused with its own wording while the table is read, since a value is parsed as one.
	/// Nothing here is defaulted: a typo must not quietly send a specialist to another role's
	/// model.
	pub fn validate_role_models(&self) -> Result<(), Error> {
		for name in self.role_models.keys() {
			crate::role_launch::parse(Some(name))?;
		}
		Ok(())
	}
}

/// What an unattended run (`refinery swarm --run`) may do with nobody to ask.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SwarmRunConfig {
	/// How long a run waits for its Convoy to go quiet, in seconds. `None` takes the default.
	pub timeout_secs: Option<u64>,
	/// The shell commands an unattended run may execute, by role. Empty means none may.
	pub shell: Vec<ShellGrant>,
	/// The MCP servers of the project's own configuration an unattended run may start, by the
	/// name each was given (`[swarm.run] mcp_servers`). The user's own and the built-in servers
	/// need no grant; a project's does, because its `.env.toml` arrives with whatever was
	/// cloned, and a run has nobody to ask. Empty grants none of them.
	pub mcp_servers: Vec<String>,
}

impl SwarmRunConfig {
	/// Whether an unattended run may start `spec` with nobody to ask: anything but a server of
	/// the project's own configuration, or one of those this policy names.
	pub fn grants_mcp(&self, spec: &McpServerSpec) -> bool {
		spec.origin != McpOrigin::Project
			|| self
				.mcp_servers
				.iter()
				.any(|name| name.trim() == spec.name.as_ref())
	}
}

/// One role's permission to run shell commands in an unattended run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellGrant {
	/// The role the grant is for. Omitted grants every role.
	pub role: Option<String>,
	/// Command patterns, each matched against the whole command: `*` stands for any run of
	/// characters and `?` for exactly one. A command carrying `;`, `&`, `|`, a backtick, `$(`,
	/// a redirection or a newline is refused whatever a pattern says.
	pub commands: Vec<String>,
}

#[cfg(test)]
mod tests;
