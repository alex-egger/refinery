//! Core swarm types: orchestrator mode, role taxonomy, runtime configuration, and depth limits.

use serde::{Deserialize, Serialize};

use super::specialists::{
	for_each_specialist, swarm_role_aliases, swarm_role_as_str, swarm_role_default_max_turns,
	swarm_role_default_model, swarm_role_enum,
};
#[cfg(test)]
use super::specialists::{swarm_role_every, swarm_role_is_specialist};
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
	#[cfg(test)]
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
	#[cfg(test)]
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
	fn the_tables_agree_and_no_name_is_listed_twice() {
		for role in SwarmRole::EVERY {
			let canonical = role.as_str();
			assert_eq!(SwarmRole::parse(canonical), *role, "{canonical}");
			assert!(
				crate::loop_v1::swarm::role_launch::CANONICAL_ROLE_NAMES.contains(&canonical),
				"{canonical} is missing from the canonical names"
			);
			assert_eq!(
				role.is_specialist(),
				!matches!(
					role,
					SwarmRole::Research
						| SwarmRole::Polecat
						| SwarmRole::ConvoyLead
						| SwarmRole::RigLead
				),
				"{canonical}"
			);
		}
		let names: Vec<&str> = SwarmRole::ALIASES.iter().map(|(name, _)| *name).collect();
		let mut sorted = names.clone();
		sorted.sort_unstable();
		sorted.dedup();
		assert_eq!(names.len(), sorted.len(), "{names:?}");
		for (name, role) in SwarmRole::ALIASES {
			assert!(SwarmRole::EVERY.contains(role), "alias {name}");
		}
	}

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
		assert_eq!(SwarmRole::parse("collector"), SwarmRole::Collector);
		assert_eq!(SwarmRole::parse("cruise"), SwarmRole::Missile);
		assert_eq!(
			SwarmRole::parse("weapons_manufacturer"),
			SwarmRole::Industry
		);
		assert_eq!(
			SwarmRole::parse("loitering_munitions"),
			SwarmRole::Loitering
		);
		assert_eq!(SwarmRole::parse("hunter_seeker"), SwarmRole::Hunter);
		assert_eq!(SwarmRole::parse("aviation"), SwarmRole::Aerial);
		assert_eq!(SwarmRole::parse("naval"), SwarmRole::Maritime);
		assert_eq!(SwarmRole::parse("air_superiority"), SwarmRole::AirSupremacy);
		assert_eq!(SwarmRole::parse("ground"), SwarmRole::Land);
		assert_eq!(SwarmRole::parse("isr"), SwarmRole::Surveillance);
		assert_eq!(SwarmRole::parse("ci"), SwarmRole::Counterintel);
		assert_eq!(SwarmRole::parse("supply"), SwarmRole::Logistics);
		assert_eq!(
			SwarmRole::parse("critical_infrastructure"),
			SwarmRole::Infrastructure
		);
		assert_eq!(SwarmRole::parse("air_defence"), SwarmRole::Defensive);
		assert_eq!(SwarmRole::parse("radar"), SwarmRole::Radar);
		assert_eq!(SwarmRole::parse("underwater_acoustics"), SwarmRole::Sonar);
		assert_eq!(SwarmRole::parse("low_observables"), SwarmRole::Stealth);
		assert_eq!(SwarmRole::parse("rust"), SwarmRole::Rust);
		assert_eq!(SwarmRole::parse("py"), SwarmRole::Python);
		assert_eq!(SwarmRole::parse("firearms"), SwarmRole::SmallArms);
		assert_eq!(SwarmRole::parse("ordnance"), SwarmRole::Munitions);
		assert_eq!(SwarmRole::parse("tactical"), SwarmRole::Tactics);
		assert_eq!(SwarmRole::parse("spacecraft"), SwarmRole::Aerospace);
		assert_eq!(SwarmRole::parse("f2t2ea"), SwarmRole::KillChain);
		assert_eq!(SwarmRole::parse("buildchain"), SwarmRole::BuildChain);
		assert_eq!(SwarmRole::parse("factory_software"), SwarmRole::ArsenalOs);
		assert_eq!(SwarmRole::parse("social_engineer"), SwarmRole::Incentives);
		assert_eq!(
			SwarmRole::parse("firstprinciples"),
			SwarmRole::FirstPrinciples
		);

		for role in SwarmRole::EVERY.iter().filter(|role| role.is_specialist()) {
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
