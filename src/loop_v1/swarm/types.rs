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
	/// Collector (leaf tier): a question researched across the web, the Wayback Machine and feeds,
	/// handed back as sources to cite.
	Collector,
	/// Cruise missile analyst (leaf tier): standoff munitions as the public record has them,
	/// the program of record, the budget line, inventory and use in open reporting.
	Missile,
	/// Defense industry analyst (leaf tier): who makes what, from the filings, the releases
	/// and the public record of awards. Nothing it says is investment advice.
	Industry,
	/// Loitering munitions analyst (leaf tier): the families as published, a cost against
	/// the cost of stopping it, and counter-UAS as doctrine describes it.
	Loitering,
	/// Hunter-seeker advisor (leaf tier): the other side's decisive point in a game scenario
	/// or a historical case, and the indicators that would show it.
	Hunter,
	/// Aviation specialist (leaf tier): a crewed aircraft's published performance, missions,
	/// availability and cost per flight hour.
	Aerial,
	/// Maritime warfare specialist (leaf tier): platform classes, fleets, shipbuilding budgets,
	/// sea lanes and chokepoints, from the public record.
	Maritime,
	/// Air supremacy analyst (leaf tier): the counter-air problem, air defence layers, and
	/// the arithmetic of sorties and refuelling.
	AirSupremacy,
	/// Land warfare specialist (leaf tier): formations from public tables of organization,
	/// doctrine, logistics arithmetic and historical cases.
	Land,
	/// Surveillance and reconnaissance specialist (leaf tier): collection plans, a sensor's
	/// published coverage, and the indicators a collection watches.
	Surveillance,
	/// Counterintelligence analyst (leaf tier): the threat as the public record documents it.
	/// It profiles no one and runs no operation.
	Counterintel,
	/// Supply chain and logistics specialist (leaf tier): lift, throughput and days of supply
	/// from published rates, and the industrial base through public awards.
	Logistics,
	/// Critical infrastructure specialist (leaf tier): an asset as its regulators and
	/// operators publish it: its capacity, its dependencies and the rules it answers to.
	Infrastructure,
	/// Defensive systems specialist (leaf tier): air and missile defence, counter-drone and
	/// hardening, as the public record has them.
	Defensive,
	/// Radar specialist (leaf tier): a radar from published specifications and textbook physics.
	Radar,
	/// Sonar specialist (leaf tier): undersea sensing from published specifications and
	/// textbook physics.
	Sonar,
	/// Low observables specialist (leaf tier): signatures as the open literature has them, and
	/// what a reduction is worth.
	Stealth,
	/// Rust expert (leaf tier): a crate read and its faults named, each with the change that
	/// would fix it. No edit is made.
	Rust,
	/// Python expert (leaf tier): a project read and its faults named, each with the change
	/// that would fix it. No edit is made.
	Python,
	/// Small arms analyst (leaf tier): small arms as the public record has them. Nothing is
	/// designed.
	SmallArms,
	/// Munitions analyst (leaf tier): conventional ammunition at the depth of a published fact
	/// sheet.
	Munitions,
	/// Tactics analyst (leaf tier): doctrine as it is published, a historical case, and a
	/// side's move in a scenario or a game.
	Tactics,
	/// Aerospace engineer (leaf tier): an aircraft or a spacecraft as its designer sees it,
	/// from published figures. No weapon is designed.
	Aerospace,
	/// Kill chain analyst (leaf tier): the loop from a sensor to an effector as public doctrine
	/// describes it. No real operation is planned and nothing real is targeted.
	KillChain,
	/// Build chain analyst (leaf tier): define, design, source, assemble, test and deploy, from
	/// the public record.
	BuildChain,
	/// Arsenal OS analyst (leaf tier): the software that runs a factory loop, as it is published.
	ArsenalOs,
	/// Incentives and social engineering analyst (leaf tier): who is paid, promoted or
	/// frightened into doing what, and a campaign as the public record describes it. It profiles
	/// no person and drafts no message meant to deceive one.
	Incentives,
	/// First principles engineer (leaf tier): a problem, or a piece of Python or Rust, taken
	/// apart to what must hold, and the smallest thing that holds it. It writes no file.
	FirstPrinciples,
}

impl SwarmRole {
	/// Every name a role answers to, in the order the schemas list them: a canonical name,
	/// then its aliases. One table, so that a parser, a schema and a refusal cannot disagree.
	pub const ALIASES: &'static [(&'static str, Self)] = &[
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
		("analyst", Self::Analyst),
		("data_analyst", Self::Analyst),
		("data-analyst", Self::Analyst),
		("analytics", Self::Analyst),
		("osint", Self::Osint),
		("osint_specialist", Self::Osint),
		("osint-specialist", Self::Osint),
		("quant", Self::Quant),
		("quant_analyst", Self::Quant),
		("quant-analyst", Self::Quant),
		("financial_analyst", Self::Quant),
		("financial-analyst", Self::Quant),
		("finance", Self::Quant),
		("defense", Self::Defense),
		("defense_specialist", Self::Defense),
		("defense-specialist", Self::Defense),
		("defence", Self::Defense),
		("military", Self::Defense),
		("cyber", Self::Cyber),
		("cyber_specialist", Self::Cyber),
		("cyber-specialist", Self::Cyber),
		("security", Self::Cyber),
		("drone", Self::Drone),
		("drone_warfare", Self::Drone),
		("drone-warfare", Self::Drone),
		("uas", Self::Drone),
		("manufacturing", Self::Manufacturing),
		("manufacturing_specialist", Self::Manufacturing),
		("manufacturing-specialist", Self::Manufacturing),
		("industrial", Self::Manufacturing),
		("production", Self::Manufacturing),
		("hardware", Self::Hardware),
		("hardware_engineer", Self::Hardware),
		("electrical", Self::Hardware),
		("electrical_engineer", Self::Hardware),
		("ee", Self::Hardware),
		("product_design", Self::Hardware),
		("practical_engineering", Self::Hardware),
		("geopolitics", Self::Geopolitics),
		("geopolitical", Self::Geopolitics),
		("geopolitical_analyst", Self::Geopolitics),
		("international_relations", Self::Geopolitics),
		("foreign_policy", Self::Geopolitics),
		("legal", Self::Legal),
		("law", Self::Legal),
		("lawyer", Self::Legal),
		("attorney", Self::Legal),
		("legal_analyst", Self::Legal),
		("cfo", Self::Cfo),
		("accounting", Self::Cfo),
		("accountant", Self::Cfo),
		("cfo_strategist", Self::Cfo),
		("controller", Self::Cfo),
		("corporate_finance", Self::Cfo),
		("collector", Self::Collector),
		("missile", Self::Missile),
		("cruise", Self::Missile),
		("cruise_missile", Self::Missile),
		("industry", Self::Industry),
		("weapons_manufacturer", Self::Industry),
		("contractor", Self::Industry),
		("loitering", Self::Loitering),
		("loitering_munitions", Self::Loitering),
		("hunter", Self::Hunter),
		("hunter_seeker", Self::Hunter),
		("aerial", Self::Aerial),
		("aviation", Self::Aerial),
		("aircraft", Self::Aerial),
		("air", Self::Aerial),
		("maritime", Self::Maritime),
		("naval", Self::Maritime),
		("navy", Self::Maritime),
		("sea", Self::Maritime),
		("air_supremacy", Self::AirSupremacy),
		("air_superiority", Self::AirSupremacy),
		("counterair", Self::AirSupremacy),
		("sead", Self::AirSupremacy),
		("land", Self::Land),
		("ground", Self::Land),
		("ground_warfare", Self::Land),
		("tactician", Self::Land),
		("surveillance", Self::Surveillance),
		("isr", Self::Surveillance),
		("reconnaissance", Self::Surveillance),
		("collection", Self::Surveillance),
		("counterintel", Self::Counterintel),
		("ci", Self::Counterintel),
		("counterintelligence", Self::Counterintel),
		("logistics", Self::Logistics),
		("supply", Self::Logistics),
		("supply_chain", Self::Logistics),
		("infrastructure", Self::Infrastructure),
		("critical_infrastructure", Self::Infrastructure),
		("infra", Self::Infrastructure),
		("defensive", Self::Defensive),
		("defensive_systems", Self::Defensive),
		("air_defense", Self::Defensive),
		("air_defence", Self::Defensive),
		("c_uas", Self::Defensive),
		("radar", Self::Radar),
		("radar_systems", Self::Radar),
		("sonar", Self::Sonar),
		("sonar_systems", Self::Sonar),
		("underwater_acoustics", Self::Sonar),
		("stealth", Self::Stealth),
		("low_observables", Self::Stealth),
		("signature_management", Self::Stealth),
		("rust", Self::Rust),
		("rust_engineer", Self::Rust),
		("python", Self::Python),
		("python_engineer", Self::Python),
		("py", Self::Python),
		("small_arms", Self::SmallArms),
		("smallarms", Self::SmallArms),
		("firearms", Self::SmallArms),
		("munitions", Self::Munitions),
		("ordnance", Self::Munitions),
		("ammunition", Self::Munitions),
		("tactics", Self::Tactics),
		("tactical", Self::Tactics),
		("aerospace", Self::Aerospace),
		("spacecraft", Self::Aerospace),
		("kill_chain", Self::KillChain),
		("killchain", Self::KillChain),
		("f2t2ea", Self::KillChain),
		("sensor_to_shooter", Self::KillChain),
		("kill_web", Self::KillChain),
		("build_chain", Self::BuildChain),
		("buildchain", Self::BuildChain),
		("arsenal_os", Self::ArsenalOs),
		("arsenalos", Self::ArsenalOs),
		("factory_software", Self::ArsenalOs),
		("incentives", Self::Incentives),
		("incentive", Self::Incentives),
		("social_engineering", Self::Incentives),
		("social_engineer", Self::Incentives),
		("first_principles", Self::FirstPrinciples),
		("firstprinciples", Self::FirstPrinciples),
		("first_principles_engineer", Self::FirstPrinciples),
	];

	/// Every role, in the order the schemas list them. For the tests that walk them all.
	#[cfg(test)]
	pub const EVERY: &'static [Self] = &[
		Self::Research,
		Self::Polecat,
		Self::ConvoyLead,
		Self::RigLead,
		Self::Analyst,
		Self::Osint,
		Self::Quant,
		Self::Defense,
		Self::Cyber,
		Self::Drone,
		Self::Manufacturing,
		Self::Hardware,
		Self::Geopolitics,
		Self::Legal,
		Self::Cfo,
		Self::Collector,
		Self::Missile,
		Self::Industry,
		Self::Loitering,
		Self::Hunter,
		Self::Aerial,
		Self::Maritime,
		Self::AirSupremacy,
		Self::Land,
		Self::Surveillance,
		Self::Counterintel,
		Self::Logistics,
		Self::Infrastructure,
		Self::Defensive,
		Self::Radar,
		Self::Sonar,
		Self::Stealth,
		Self::Rust,
		Self::Python,
		Self::SmallArms,
		Self::Munitions,
		Self::Tactics,
		Self::Aerospace,
		Self::KillChain,
		Self::BuildChain,
		Self::ArsenalOs,
		Self::Incentives,
		Self::FirstPrinciples,
	];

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
		matches!(
			self,
			Self::Analyst
				| Self::Osint
				| Self::Quant
				| Self::Defense
				| Self::Cyber
				| Self::Drone
				| Self::Manufacturing
				| Self::Hardware
				| Self::Geopolitics
				| Self::Legal
				| Self::Cfo
				| Self::Collector
				| Self::Missile
				| Self::Industry
				| Self::Loitering
				| Self::Hunter
				| Self::Aerial
				| Self::Maritime
				| Self::AirSupremacy
				| Self::Land
				| Self::Surveillance
				| Self::Counterintel
				| Self::Logistics
				| Self::Infrastructure
				| Self::Defensive
				| Self::Radar
				| Self::Sonar
				| Self::Stealth
				| Self::Rust
				| Self::Python
				| Self::SmallArms
				| Self::Munitions
				| Self::Tactics
				| Self::Aerospace
				| Self::KillChain
				| Self::BuildChain
				| Self::ArsenalOs
				| Self::Incentives
				| Self::FirstPrinciples
		)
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
			Self::Collector => "collector",
			Self::Missile => "missile",
			Self::Industry => "industry",
			Self::Loitering => "loitering",
			Self::Hunter => "hunter",
			Self::Aerial => "aerial",
			Self::Maritime => "maritime",
			Self::AirSupremacy => "air_supremacy",
			Self::Land => "land",
			Self::Surveillance => "surveillance",
			Self::Counterintel => "counterintel",
			Self::Logistics => "logistics",
			Self::Infrastructure => "infrastructure",
			Self::Defensive => "defensive",
			Self::Radar => "radar",
			Self::Sonar => "sonar",
			Self::Stealth => "stealth",
			Self::Rust => "rust",
			Self::Python => "python",
			Self::SmallArms => "small_arms",
			Self::Munitions => "munitions",
			Self::Tactics => "tactics",
			Self::Aerospace => "aerospace",
			Self::KillChain => "kill_chain",
			Self::BuildChain => "build_chain",
			Self::ArsenalOs => "arsenal_os",
			Self::Incentives => "incentives",
			Self::FirstPrinciples => "first_principles",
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
			| Self::Collector
			| Self::Missile
			| Self::Industry
			| Self::Loitering
			| Self::Hunter
			| Self::Aerial
			| Self::Maritime
			| Self::AirSupremacy
			| Self::Land
			| Self::Surveillance
			| Self::Counterintel
			| Self::Logistics
			| Self::Infrastructure
			| Self::Defensive
			| Self::Radar
			| Self::Sonar
			| Self::Stealth
			| Self::Rust
			| Self::Python
			| Self::SmallArms
			| Self::Munitions
			| Self::Tactics
			| Self::Aerospace
			| Self::KillChain
			| Self::BuildChain
			| Self::ArsenalOs
			| Self::Incentives
			| Self::FirstPrinciples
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
			| Self::Collector
			| Self::Missile
			| Self::Industry
			| Self::Loitering
			| Self::Hunter
			| Self::Aerial
			| Self::Maritime
			| Self::AirSupremacy
			| Self::Land
			| Self::Surveillance
			| Self::Counterintel
			| Self::Logistics
			| Self::Infrastructure
			| Self::Defensive
			| Self::Radar
			| Self::Sonar
			| Self::Stealth
			| Self::Rust
			| Self::Python
			| Self::SmallArms
			| Self::Munitions
			| Self::Tactics
			| Self::Aerospace
			| Self::KillChain
			| Self::BuildChain
			| Self::ArsenalOs
			| Self::Incentives
			| Self::FirstPrinciples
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
