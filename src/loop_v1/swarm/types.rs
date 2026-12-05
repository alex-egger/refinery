//! Core swarm types: orchestrator mode, role taxonomy, runtime configuration, and depth limits.

use serde::{Deserialize, Serialize};

use crate::loop_v1::model::ModelSpec;

pub(crate) use super::tool_exposure;

/// Default maximum swarm hierarchy depth:
/// Depth 0 (Mayor) -> Depth 1 (Rig Lead) -> Depth 2 (Convoy Lead) -> Depth 3..4 (Polecats / Scouts).
pub(crate) const DEFAULT_MAX_SWARM_DEPTH: usize = 4;

/// Hard safety ceiling on nested swarm depth to prevent runaway recursive agent explosions.
pub(crate) const MAX_SWARM_DEPTH_CEILING: usize = 8;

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

/// Multi-tier swarm agent roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmRole {
	/// Read-only reconnaissance scout (leaf tier).
	Research,
	/// Isolated Git-worktree code implementation & local check worker (leaf tier; alias `engineer`).
	Polecat,
	/// Mid-tier wave orchestrator: reads code, decomposes into atomic Git-worktree task Convoys, spawns Polecats/Scouts.
	ConvoyLead,
	/// High-tier epic orchestrator: decomposes Rigs into Convoys and manages Convoy Leads.
	RigLead,
	/// Data analyst (leaf tier): profiles a workspace's CSV or TSV and runs pandas or polars on
	/// it through `shell`, every command behind the user's approval.
	Analyst,
	/// Open-source intelligence specialist (leaf tier): DNS, certificate and HTTP lookups plus
	/// the public web.
	Osint,
	/// Quantitative / financial analyst (leaf tier): the analyst's tools and method, turned to
	/// prices, returns, volatility and backtests.
	Quant,
	/// Defense specialist (leaf tier): programs, budgets and doctrine from public documents.
	Defense,
	/// Cyber specialist (leaf tier): public advisories, what a host exposes, and the scanners
	/// the user has installed, each command behind the user's approval.
	Cyber,
	/// Drone warfare specialist (leaf tier): uncrewed systems in conflict, from open sources.
	Drone,
	/// Manufacturing and industrial production specialist (leaf tier): a line's data, with the
	/// analyst's tools.
	Manufacturing,
	/// Hardware and product design engineer (leaf tier): a requirement, a trade study, the parts,
	/// the tolerances and the cost, with the datasheets.
	Hardware,
	/// Geopolitical analyst (leaf tier): a region, an actor, a conflict or a decision, from the
	/// public record.
	Geopolitics,
	/// Legal analyst (leaf tier): a contract, a statute, a regulation or a dispute, from the
	/// primary sources. Never legal advice.
	Legal,
	/// Accounting and CFO strategist (leaf tier): the statements, the runway, the unit economics
	/// and the covenants.
	Cfo,
}

impl SwarmRole {
	pub fn parse(raw: &str) -> Self {
		match raw.trim().to_ascii_lowercase().as_str() {
			"polecat" | "engineer" | "worker" | "impl" => Self::Polecat,
			"convoy_lead" | "convoy-lead" | "lead" | "planner" => Self::ConvoyLead,
			"rig_lead" | "rig-lead" | "epic_lead" | "architect" => Self::RigLead,
			"analyst" | "data_analyst" | "data-analyst" | "analytics" => Self::Analyst,
			"osint" | "osint_specialist" | "osint-specialist" => Self::Osint,
			"quant" | "quant_analyst" | "quant-analyst" | "financial_analyst"
			| "financial-analyst" | "finance" => Self::Quant,
			"defense" | "defense_specialist" | "defense-specialist" | "defence"
			| "military" => Self::Defense,
			"cyber" | "cyber_specialist" | "cyber-specialist" | "security" => Self::Cyber,
			"drone" | "drone_warfare" | "drone-warfare" | "uas" => Self::Drone,
			"manufacturing"
			| "manufacturing_specialist"
			| "manufacturing-specialist"
			| "industrial"
			| "production" => Self::Manufacturing,
			"hardware"
			| "hardware_engineer"
			| "electrical"
			| "electrical_engineer"
			| "ee"
			| "product_design"
			| "practical_engineering" => Self::Hardware,
			"geopolitics"
			| "geopolitical"
			| "geopolitical_analyst"
			| "international_relations"
			| "foreign_policy" => Self::Geopolitics,
			"legal" | "law" | "lawyer" | "attorney" | "legal_analyst" => Self::Legal,
			"cfo" | "accounting" | "accountant" | "cfo_strategist" | "controller"
			| "corporate_finance" => Self::Cfo,
			_ => Self::Research,
		}
	}

	pub fn as_str(self) -> &'static str {
		match self {
			Self::Research => "research",
			Self::Polecat => "polecat",
			Self::ConvoyLead => "convoy_lead",
			Self::RigLead => "rig_lead",
			Self::Analyst => "analyst",
			Self::Osint => "osint",
			Self::Quant => "quant",
			Self::Defense => "defense",
			Self::Cyber => "cyber",
			Self::Drone => "drone",
			Self::Manufacturing => "manufacturing",
			Self::Hardware => "hardware",
			Self::Geopolitics => "geopolitics",
			Self::Legal => "legal",
			Self::Cfo => "cfo",
		}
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
		match self {
			Self::RigLead | Self::ConvoyLead => cfg.lead_model.clone(),
			Self::Polecat | Self::Research => cfg.worker_model.clone(),
			Self::Analyst
			| Self::Osint
			| Self::Quant
			| Self::Defense
			| Self::Cyber
			| Self::Drone
			| Self::Hardware
			| Self::Geopolitics
			| Self::Legal
			| Self::Cfo
			| Self::Manufacturing => cfg.lead_model.clone(),
		}
	}

	/// Default turn budget tuned per tier so atomic Polecats stay crisp and fast.
	pub fn default_max_turns(self, fallback_subagent_turns: usize) -> usize {
		match self {
			Self::RigLead => fallback_subagent_turns.max(80),
			Self::ConvoyLead => fallback_subagent_turns.max(60),
			Self::Polecat => fallback_subagent_turns.clamp(25, 60),
			Self::Research
			| Self::Analyst
			| Self::Osint
			| Self::Quant
			| Self::Defense
			| Self::Cyber
			| Self::Drone
			| Self::Hardware
			| Self::Geopolitics
			| Self::Legal
			| Self::Cfo
			| Self::Manufacturing => fallback_subagent_turns.clamp(20, 40),
		}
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
	/// Default model for mid-tier `rig_lead` and `convoy_lead` agents.
	pub lead_model: ModelSpec,
	/// Default model for leaf `polecat` and `research` workers.
	pub worker_model: ModelSpec,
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
			lead_model: ModelSpec::Glm,
			worker_model: ModelSpec::Cheap,
			mayor_mcp_allowlist: vec!["sequential_thinking".to_string()],
			worker_mcp_ceiling: Vec::new(),
			root_mcp_exposure: Vec::new(),
		}
	}
}

impl SwarmConfig {
	pub fn sanitized(mut self) -> Self {
		self.max_depth = self.max_depth.clamp(1, MAX_SWARM_DEPTH_CEILING);
		self.max_refinery_retries = self.max_refinery_retries.min(5);
		self
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn orchestrator_mode_and_role_parsing_cover_aliases() {
		assert_eq!(
			OrchestratorMode::parse("mayor"),
			Some(OrchestratorMode::Mayor)
		);
		assert_eq!(
			OrchestratorMode::parse("SWARM"),
			Some(OrchestratorMode::Mayor)
		);
		assert_eq!(
			OrchestratorMode::parse("standard"),
			Some(OrchestratorMode::Standard)
		);
		assert_eq!(OrchestratorMode::parse("bogus"), None);

		assert_eq!(SwarmRole::parse("engineer"), SwarmRole::Polecat);
		assert_eq!(SwarmRole::parse("polecat"), SwarmRole::Polecat);
		assert_eq!(SwarmRole::parse("convoy_lead"), SwarmRole::ConvoyLead);
		assert_eq!(SwarmRole::parse("rig_lead"), SwarmRole::RigLead);
		assert_eq!(SwarmRole::parse("research"), SwarmRole::Research);
		assert_eq!(SwarmRole::parse("analyst"), SwarmRole::Analyst);
		assert_eq!(SwarmRole::parse("Data-Analyst"), SwarmRole::Analyst);
		assert_eq!(SwarmRole::parse("osint_specialist"), SwarmRole::Osint);
		assert_eq!(SwarmRole::parse("financial-analyst"), SwarmRole::Quant);
		assert_eq!(SwarmRole::parse("military"), SwarmRole::Defense);
		assert_eq!(SwarmRole::parse("security"), SwarmRole::Cyber);
		assert_eq!(SwarmRole::parse("uas"), SwarmRole::Drone);
		assert_eq!(SwarmRole::parse("production"), SwarmRole::Manufacturing);
		assert_eq!(SwarmRole::parse("ee"), SwarmRole::Hardware);
		assert_eq!(
			SwarmRole::parse("international_relations"),
			SwarmRole::Geopolitics
		);
		assert_eq!(SwarmRole::parse("attorney"), SwarmRole::Legal);
		assert_eq!(SwarmRole::parse("controller"), SwarmRole::Cfo);
		for role in [
			SwarmRole::Analyst,
			SwarmRole::Osint,
			SwarmRole::Quant,
			SwarmRole::Defense,
			SwarmRole::Cyber,
			SwarmRole::Drone,
			SwarmRole::Manufacturing,
			SwarmRole::Hardware,
			SwarmRole::Geopolitics,
			SwarmRole::Legal,
			SwarmRole::Cfo,
		] {
			assert!(!role.mutates_workspace());
			assert!(!role.can_orchestrate(0, 4));
			assert_eq!(role.default_model(&SwarmConfig::default()), ModelSpec::Glm);
			assert_eq!(role.default_max_turns(80), 40);
			assert_eq!(role.default_max_turns(30), 30);
		}

		assert!(SwarmRole::ConvoyLead.can_orchestrate(1, 4));
		assert!(!SwarmRole::ConvoyLead.can_orchestrate(4, 4));
		assert!(!SwarmRole::Polecat.can_orchestrate(1, 4));
	}
}
