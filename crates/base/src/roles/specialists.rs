//! The one list of the read-only specialists: every specialist exactly once, each with what
//! was hand-kept apart about it: its variant, its names, its aliases, its pack kind, its
//! prompt and its method, and the pack tools its prompt names. Every table below that names a
//! specialist is one expansion of [`for_each_specialist`].

#[macro_export]
macro_rules! for_each_specialist {
	($callback:ident $(, $extra:tt)*) => {
		$callback! { [ $($extra),* ]
			/// Data analyst (leaf tier): profiles a workspace's CSV or TSV and runs pandas or polars on
			/// it through `shell`, every command behind the user's approval.
			(Analyst, "analyst", ANALYST, DATA_ANALYSIS, "data-analysis", ANALYST_TOOLS,
				["analyst", "data_analyst", "data-analyst", "analytics"]),
			/// Open-source intelligence specialist (leaf tier): DNS, certificate and HTTP lookups plus
			/// the public web.
			(Osint, "osint", OSINT, OSINT_METHOD, "osint-method", OSINT_TOOLS,
				["osint", "osint_specialist", "osint-specialist"]),
			/// Quantitative / financial analyst (leaf tier): the analyst's tools and method, turned to
			/// prices, returns, volatility and backtests.
			(Quant, "quant", QUANT, QUANT_RESEARCH, "quant-research", QUANT_TOOLS,
				["quant", "quant_analyst", "quant-analyst", "financial_analyst", "financial-analyst", "finance"]),
			/// Defense specialist (leaf tier): programs, budgets and doctrine from public documents.
			(Defense, "defense", DEFENSE, DEFENSE_ANALYSIS, "defense-analysis", DEFENSE_TOOLS,
				["defense", "defense_specialist", "defense-specialist", "defence", "military"]),
			/// Cyber specialist (leaf tier): public advisories, what a host exposes, and the scanners
			/// the user has installed, each command behind the user's approval.
			(Cyber, "cyber", CYBER, CYBER_REVIEW, "cyber-review", CYBER_TOOLS,
				["cyber", "cyber_specialist", "cyber-specialist", "security"]),
			/// Drone warfare specialist (leaf tier): uncrewed systems in conflict, from open sources.
			(Drone, "drone", DRONE, DRONE_ANALYSIS, "drone-analysis", DRONE_TOOLS,
				["drone", "drone_warfare", "drone-warfare", "uas"]),
			/// Manufacturing and industrial production specialist (leaf tier): a line's data, with the
			/// analyst's tools.
			(Manufacturing, "manufacturing", MANUFACTURING, PRODUCTION_ANALYSIS, "production-analysis", MANUFACTURING_TOOLS,
				["manufacturing", "manufacturing_specialist", "manufacturing-specialist", "industrial", "production"]),
			/// Hardware and product design engineer (leaf tier): a requirement, a trade study, the parts,
			/// the tolerances and the cost, with the datasheets.
			(Hardware, "hardware", HARDWARE, HARDWARE_DESIGN, "hardware-design", HARDWARE_TOOLS,
				["hardware", "hardware_engineer", "electrical", "electrical_engineer", "ee", "product_design", "practical_engineering"]),
			/// Geopolitical analyst (leaf tier): a region, an actor, a conflict or a decision, from the
			/// public record.
			(Geopolitics, "geopolitics", GEOPOLITICS, GEOPOLITICAL_ANALYSIS, "geopolitical-analysis", GEOPOLITICS_TOOLS,
				["geopolitics", "geopolitical", "geopolitical_analyst", "international_relations", "foreign_policy"]),
			/// Legal analyst (leaf tier): a contract, a statute, a regulation or a dispute, from the
			/// primary sources. Never legal advice.
			(Legal, "legal", LEGAL, LEGAL_ANALYSIS, "legal-analysis", LEGAL_TOOLS,
				["legal", "law", "lawyer", "attorney", "legal_analyst"]),
			/// Accounting and CFO strategist (leaf tier): the statements, the runway, the unit economics
			/// and the covenants.
			(Cfo, "cfo", CFO, CFO_STRATEGY, "cfo-strategy", CFO_TOOLS,
				["cfo", "accounting", "accountant", "cfo_strategist", "controller", "corporate_finance"]),
			/// Collector (leaf tier): a question researched across the web, the Wayback Machine and feeds,
			/// handed back as sources to cite.
			(Collector, "collector", COLLECTOR, COLLECTION, "collection", COLLECTOR_TOOLS,
				["collector"]),
			/// Cruise missile analyst (leaf tier): standoff munitions as the public record has them,
			/// the program of record, the budget line, inventory and use in open reporting.
			(Missile, "missile", MISSILE, MISSILE_ANALYSIS, "missile-analysis", MISSILE_TOOLS,
				["missile", "cruise", "cruise_missile"]),
			/// Defense industry analyst (leaf tier): who makes what, from the filings, the releases
			/// and the public record of awards. Nothing it says is investment advice.
			(Industry, "industry", INDUSTRY, DEFENSE_INDUSTRY, "defense-industry", INDUSTRY_TOOLS,
				["industry", "weapons_manufacturer", "contractor"]),
			/// Loitering munitions analyst (leaf tier): the families as published, a cost against
			/// the cost of stopping it, and counter-UAS as doctrine describes it.
			(Loitering, "loitering", LOITERING, LOITERING_MUNITIONS, "loitering-munitions", LOITERING_TOOLS,
				["loitering", "loitering_munitions"]),
			/// Hunter-seeker advisor (leaf tier): the other side's decisive point in a game scenario
			/// or a historical case, and the indicators that would show it.
			(Hunter, "hunter", HUNTER, HUNTER_SEEKER, "hunter-seeker", HUNTER_TOOLS,
				["hunter", "hunter_seeker"]),
			/// Aviation specialist (leaf tier): a crewed aircraft's published performance, missions,
			/// availability and cost per flight hour.
			(Aerial, "aerial", AERIAL, AERIAL_PLATFORMS, "aerial-platforms", AERIAL_TOOLS,
				["aerial", "aviation", "aircraft", "air"]),
			/// Maritime warfare specialist (leaf tier): platform classes, fleets, shipbuilding budgets,
			/// sea lanes and chokepoints, from the public record.
			(Maritime, "maritime", MARITIME, MARITIME_ANALYSIS, "maritime-analysis", MARITIME_TOOLS,
				["maritime", "naval", "navy", "sea"]),
			/// Air supremacy analyst (leaf tier): the counter-air problem, air defence layers, and
			/// the arithmetic of sorties and refuelling.
			(AirSupremacy, "air_supremacy", AIRSUPREMACY, COUNTERAIR_ANALYSIS, "counterair-analysis", AIR_SUPREMACY_TOOLS,
				["air_supremacy", "air_superiority", "counterair", "sead"]),
			/// Land warfare specialist (leaf tier): formations from public tables of organization,
			/// doctrine, logistics arithmetic and historical cases.
			(Land, "land", LAND, LAND_WARFARE_ANALYSIS, "land-warfare-analysis", LAND_TOOLS,
				["land", "ground", "ground_warfare", "tactician"]),
			/// Surveillance and reconnaissance specialist (leaf tier): collection plans, a sensor's
			/// published coverage, and the indicators a collection watches.
			(Surveillance, "surveillance", SURVEILLANCE, ISR_ANALYSIS, "isr-analysis", SURVEILLANCE_TOOLS,
				["surveillance", "isr", "reconnaissance", "collection"]),
			/// Counterintelligence analyst (leaf tier): the threat as the public record documents it.
			/// It profiles no one and runs no operation.
			(Counterintel, "counterintel", COUNTERINTEL, CI_ANALYSIS, "ci-analysis", COUNTERINTEL_TOOLS,
				["counterintel", "ci", "counterintelligence"]),
			/// Supply chain and logistics specialist (leaf tier): lift, throughput and days of supply
			/// from published rates, and the industrial base through public awards.
			(Logistics, "logistics", LOGISTICS, LOGISTICS_ANALYSIS, "logistics-analysis", LOGISTICS_TOOLS,
				["logistics", "supply", "supply_chain"]),
			/// Critical infrastructure specialist (leaf tier): an asset as its regulators and
			/// operators publish it: its capacity, its dependencies and the rules it answers to.
			(Infrastructure, "infrastructure", INFRASTRUCTURE, INFRASTRUCTURE_ANALYSIS, "infrastructure-analysis", INFRASTRUCTURE_TOOLS,
				["infrastructure", "critical_infrastructure", "infra"]),
			/// Defensive systems specialist (leaf tier): air and missile defence, counter-drone and
			/// hardening, as the public record has them.
			(Defensive, "defensive", DEFENSIVE, DEFENSIVE_SYSTEMS, "defensive-systems", DEFENSIVE_TOOLS,
				["defensive", "defensive_systems", "air_defense", "air_defence", "c_uas"]),
			/// Radar specialist (leaf tier): a radar from published specifications and textbook physics.
			(Radar, "radar", RADAR, RADAR_ANALYSIS, "radar-analysis", RADAR_TOOLS,
				["radar", "radar_systems"]),
			/// Sonar specialist (leaf tier): undersea sensing from published specifications and
			/// textbook physics.
			(Sonar, "sonar", SONAR, SONAR_ANALYSIS, "sonar-analysis", SONAR_TOOLS,
				["sonar", "sonar_systems", "underwater_acoustics"]),
			/// Low observables specialist (leaf tier): signatures as the open literature has them, and
			/// what a reduction is worth.
			(Stealth, "stealth", STEALTH, LOW_OBSERVABLES, "low-observables", STEALTH_TOOLS,
				["stealth", "low_observables", "signature_management"]),
			/// Rust expert (leaf tier): a crate read and its faults named, each with the change that
			/// would fix it. No edit is made.
			(Rust, "rust", RUST, RUST_REVIEW, "rust-review", RUST_TOOLS,
				["rust", "rust_engineer"]),
			/// Python expert (leaf tier): a project read and its faults named, each with the change
			/// that would fix it. No edit is made.
			(Python, "python", PYTHON, PYTHON_REVIEW, "python-review", PYTHON_TOOLS,
				["python", "python_engineer", "py"]),
			/// Small arms analyst (leaf tier): small arms as the public record has them. Nothing is
			/// designed.
			(SmallArms, "small_arms", SMALL_ARMS, SMALL_ARMS_ANALYSIS, "small-arms-analysis", SMALL_ARMS_TOOLS,
				["small_arms", "smallarms", "firearms"]),
			/// Munitions analyst (leaf tier): conventional ammunition at the depth of a published fact
			/// sheet.
			(Munitions, "munitions", MUNITIONS, MUNITIONS_ANALYSIS, "munitions-analysis", MUNITIONS_TOOLS,
				["munitions", "ordnance", "ammunition"]),
			/// Tactics analyst (leaf tier): doctrine as it is published, a historical case, and a
			/// side's move in a scenario or a game.
			(Tactics, "tactics", TACTICS, TACTICS_ANALYSIS, "tactics-analysis", TACTICS_TOOLS,
				["tactics", "tactical"]),
			/// Aerospace engineer (leaf tier): an aircraft or a spacecraft as its designer sees it,
			/// from published figures. No weapon is designed.
			(Aerospace, "aerospace", AEROSPACE, AEROSPACE_ENGINEERING, "aerospace-engineering", AEROSPACE_TOOLS,
				["aerospace", "spacecraft"]),
			/// Kill chain analyst (leaf tier): the loop from a sensor to an effector as public doctrine
			/// describes it. No real operation is planned and nothing real is targeted.
			(KillChain, "kill_chain", KILL_CHAIN, KILL_CHAIN_ANALYSIS, "kill-chain-analysis", KILL_CHAIN_TOOLS,
				["kill_chain", "killchain", "f2t2ea", "sensor_to_shooter", "kill_web"]),
			/// Build chain analyst (leaf tier): define, design, source, assemble, test and deploy, from
			/// the public record.
			(BuildChain, "build_chain", BUILD_CHAIN, BUILD_CHAIN_ANALYSIS, "build-chain-analysis", BUILD_CHAIN_TOOLS,
				["build_chain", "buildchain"]),
			/// Arsenal OS analyst (leaf tier): the software that runs a factory loop, as it is published.
			(ArsenalOs, "arsenal_os", ARSENAL_OS, ARSENAL_OS_ANALYSIS, "arsenal-os-analysis", ARSENAL_OS_TOOLS,
				["arsenal_os", "arsenalos", "factory_software"]),
			/// Incentives and social engineering analyst (leaf tier): who is paid, promoted or
			/// frightened into doing what, and a campaign as the public record describes it. It profiles
			/// no person and drafts no message meant to deceive one.
			(Incentives, "incentives", INCENTIVES, INCENTIVES_ANALYSIS, "incentives-analysis", INCENTIVES_TOOLS,
				["incentives", "incentive", "social_engineering", "social_engineer"]),
			/// First principles engineer (leaf tier): a problem, or a piece of Python or Rust, taken
			/// apart to what must hold, and the smallest thing that holds it. It writes no file.
			(FirstPrinciples, "first_principles", FIRST_PRINCIPLES, FIRST_PRINCIPLES_ENGINEERING, "first-principles-engineering", FIRST_PRINCIPLES_TOOLS,
				["first_principles", "firstprinciples", "first_principles_engineer"]),
			/// Blue team analyst (leaf tier): this machine read, layer by layer, for what should
			/// not be running, listening or starting on its own. It changes nothing and never
			/// calls a machine clean.
			(BlueTeam, "blue_team", BLUE_TEAM, HOST_INTEGRITY, "host-integrity", BLUE_TEAM_TOOLS,
				["blue_team", "blueteam", "blue", "defender", "host_defense", "host_integrity", "soc"]),
		}
	};
}
pub use for_each_specialist;

/// The whole `SwarmRole` enum, generated from the list: the site passes its four core variants, and every specialist variant arrives here.
macro_rules! swarm_role_enum {
	([{ $($core:tt)* }] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		/// Multi-tier swarm agent roles.
		#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
		#[serde(rename_all = "snake_case")]
		pub enum SwarmRole {
			$($core)*
			$( $(#[$doc])* $variant, )*
		}
	};
}
pub(crate) use swarm_role_enum;

/// The role name table, generated from the list: the site passes the four core roles' entries.
macro_rules! swarm_role_aliases {
	([{ $($core:tt)* }] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		&[ $($core)* $( $(($alias, Self::$variant),)* )* ]
	};
}
pub(crate) use swarm_role_aliases;

/// Every role, generated from the list: the site passes the four core roles.
#[cfg(any(test, feature = "test-support"))]
macro_rules! swarm_role_every {
	([{ $($core:tt)* }] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		&[ $($core)* $(Self::$variant,)* ]
	};
}
#[cfg(any(test, feature = "test-support"))]
pub(crate) use swarm_role_every;

/// The specialist or-pattern `is_specialist` matches.
#[cfg(any(test, feature = "test-support"))]
macro_rules! swarm_role_is_specialist {
	([$self_:expr] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		matches!($self_, $(Self::$variant)|*)
	};
}
#[cfg(any(test, feature = "test-support"))]
pub(crate) use swarm_role_is_specialist;

/// Each role's canonical name, for `as_str`: the four core arms stay at the site.
macro_rules! swarm_role_as_str {
	([$self_:expr] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		match $self_ {
			Self::Research => "research",
			Self::Polecat => "polecat",
			Self::ConvoyLead => "convoy_lead",
			Self::RigLead => "rig_lead",
			$( Self::$variant => $name, )*
		}
	};
}
pub(crate) use swarm_role_as_str;

/// The whole `default_model` match: every specialist runs on the lead model.
macro_rules! swarm_role_default_model {
	([$self_:expr, $cfg:expr] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		match $self_ {
			Self::RigLead | Self::ConvoyLead => $cfg.lead_model.clone(),
			Self::Polecat | Self::Research => $cfg.worker_model.clone(),
			$( Self::$variant )|* => $cfg.lead_model.clone(),
		}
	};
}
pub(crate) use swarm_role_default_model;

/// The whole `default_max_turns` match: every specialist reads at the subagent pace.
macro_rules! swarm_role_default_max_turns {
	([$self_:expr, $fallback:expr] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		match $self_ {
			Self::RigLead => $fallback.max(80),
			Self::ConvoyLead => $fallback.max(60),
			Self::Polecat => $fallback.clamp(25, 60),
			// The Scout reads at the specialists' pace.
			Self::Research $(| Self::$variant)* => $fallback.clamp(20, 40),
		}
	};
}
pub(crate) use swarm_role_default_max_turns;

/// The schema's canonical role names, generated from the list: the site passes the four core roles' names.
macro_rules! canonical_role_names {
	([{ $($core:tt)* }] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		&[ $($core)* $($name,)* ]
	};
}
pub(crate) use canonical_role_names;

/// The specialist lookup's arms: each role to the `Specialist` const that describes it.
#[macro_export]
macro_rules! specialist_lookup {
	([$role_:expr] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		match $role_ {
			$( SwarmRole::$variant => Some(&$spec), )*
			_ => None,
		}
	};
}
pub use specialist_lookup;

/// The whole `ToolPackKind` enum, generated from the list: the site passes its three tier kinds, and every specialist's sandbox arrives here.
#[macro_export]
macro_rules! pack_kind_enum {
	([{ $($core:tt)* }] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		/// The mutually exclusive sandboxes used by child subagents: three by tier, and one for each
		/// specialist.
		#[derive(Debug, Clone, Copy, PartialEq, Eq)]
		pub enum ToolPackKind {
			$($core)*
			$( $variant, )*
		}
	};
}
pub use pack_kind_enum;

/// The specialist arms of the pack compiler: each role to its kind and its tools.
#[macro_export]
macro_rules! pack_specialist_match {
	([$role_:expr] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		match $role_ {
			$( SwarmRole::$variant => (ToolPackKind::$variant, $tools), )*
			_ => (ToolPackKind::Research, RESEARCH_TOOLS),
		}
	};
}
pub use pack_specialist_match;

/// The built-in methods' index entries: each specialist carries the skill that is its method.
#[macro_export]
macro_rules! skill_builtin_entries {
	([{ $($extra:tt)* }] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		&[ $(($skill, $method),)* $($extra)* ]
	};
}
pub use skill_builtin_entries;

/// The roles that carry a method, generated from the list: each specialist to its method and the
/// canonical name of the role whose preamble carries it.
#[macro_export]
macro_rules! skill_owner_roles {
	([$($empty:tt)*] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		&[ $(($skill, $name),)* ]
	};
}
pub use skill_owner_roles;

/// Each specialist's method, and the canonical name of the role that carries it.
pub const SKILL_OWNERS: &[(&str, &str)] = for_each_specialist!(skill_owner_roles);

/// The canonical role whose built-in method is `skill`, when a specialist carries it.
pub fn specialist_role_for_skill(skill: &str) -> Option<&'static str> {
	SKILL_OWNERS
		.iter()
		.find(|(carried, _)| *carried == skill)
		.map(|(_, role)| *role)
}

/// The role list the two `delegate_task` schemas carry, generated from the list: the site passes the five names before the specialists, `engineer` among them.
macro_rules! delegate_schema_roles {
	([{ $($core:tt)* }] $( $(#[$doc:meta])* ($variant:ident, $name:literal, $spec:ident, $method:ident, $skill:literal, $tools:ident, [$($alias:literal),* $(,)?]) ),* $(,)?) => {
		&[ $($core)* $($name,)* ]
	};
}
/// The role `enum` of the two `delegate_task` schemas: every name the tool answers to.
pub const DELEGATE_ROLE_ENUM: &[&str] = for_each_specialist!(delegate_schema_roles,
{
	"research",
	"polecat",
	"engineer",
	"convoy_lead",
	"rig_lead",
});
