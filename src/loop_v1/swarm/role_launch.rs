//! Role parsing for delegated subagent launches and Convoy task creation.

use super::SwarmRole;

/// Accepted user-facing role names paired with their canonical launch role.
///
/// Shared by the strict delegate parser and the strict Convoy creation parser.
pub(crate) const ROLE_ALIASES: &[(&str, SwarmRole)] = SwarmRole::ALIASES;

/// Canonical role names exposed by the `swarm_orchestrate` schema.
pub(crate) const CANONICAL_ROLE_NAMES: &[&str] = &[
	"research",
	"polecat",
	"convoy_lead",
	"rig_lead",
	"analyst",
	"osint",
	"quant",
	"defense",
	"cyber",
	"drone",
	"manufacturing",
	"hardware",
	"geopolitics",
	"legal",
	"cfo",
	"collector",
	"missile",
	"industry",
	"loitering",
	"hunter",
	"aerial",
	"maritime",
	"air_supremacy",
	"land",
	"surveillance",
	"counterintel",
	"logistics",
	"infrastructure",
	"defensive",
	"radar",
	"sonar",
	"stealth",
	"rust",
	"python",
	"small_arms",
	"munitions",
	"tactics",
	"aerospace",
	"kill_chain",
	"build_chain",
	"arsenal_os",
	"incentives",
	"first_principles",
];

fn canonical_role(raw: &str) -> Option<SwarmRole> {
	let normalized = raw.trim().to_ascii_lowercase();
	ROLE_ALIASES
		.iter()
		.find(|(alias, _)| *alias == normalized.as_str())
		.map(|(_, role)| *role)
}

/// What a role can be called, as both refusals say.
fn expected_roles() -> String {
	format!(
		"research, polecat/engineer, convoy_lead, rig_lead, or a specialist: {}",
		CANONICAL_ROLE_NAMES[4..].join(", ")
	)
}

/// Parse a requested delegate role into its canonical name and typed [`SwarmRole`].
///
/// `None` or blank input keeps the historical research default; every other
/// unrecognised name is rejected so typos cannot silently change tool access.
pub fn parse(raw: Option<&str>) -> Result<(&'static str, SwarmRole), String> {
	let default = (SwarmRole::Research.as_str(), SwarmRole::Research);
	let Some(raw) = raw else {
		return Ok(default);
	};
	if raw.trim().is_empty() {
		return Ok(default);
	}
	canonical_role(raw)
		.map(|role| (role.as_str(), role))
		.ok_or_else(|| {
			format!(
				"unknown subagent role `{raw}`; expected {}",
				expected_roles()
			)
		})
}

/// Strictly parse a Convoy task role: `None`/blank defaults to `polecat`.
///
/// Convoy creation mutates persistent state, so every non-empty role must match a known
/// canonical name or alias before `create_convoy` touches the store. Unlike [`parse`],
/// the blank default is the mutating leaf role rather than read-only research.
pub(crate) fn parse_convoy(raw: Option<&str>) -> Result<SwarmRole, String> {
	let Some(raw) = raw else {
		return Ok(SwarmRole::Polecat);
	};
	if raw.trim().is_empty() {
		return Ok(SwarmRole::Polecat);
	}
	canonical_role(raw).ok_or_else(|| {
		format!(
			"unknown convoy task role `{raw}`; expected {}",
			expected_roles()
		)
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn none_and_blank_default_to_research() {
		for raw in [None, Some(""), Some("   ")] {
			let (name, role) = parse(raw).expect("blank role stays valid");
			assert_eq!(name, "research");
			assert_eq!(role, SwarmRole::Research);
		}
	}

	#[test]
	fn canonicalizes_engineer_and_lead_aliases() {
		let cases = [
			("engineer", SwarmRole::Polecat),
			(" ENGINEER ", SwarmRole::Polecat),
			("worker", SwarmRole::Polecat),
			("impl", SwarmRole::Polecat),
			("polecat", SwarmRole::Polecat),
			("convoy_lead", SwarmRole::ConvoyLead),
			("lead", SwarmRole::ConvoyLead),
			("rig_lead", SwarmRole::RigLead),
			("architect", SwarmRole::RigLead),
			("research", SwarmRole::Research),
			("analyst", SwarmRole::Analyst),
			("data-analyst", SwarmRole::Analyst),
			("analytics", SwarmRole::Analyst),
			("osint", SwarmRole::Osint),
			("OSINT_SPECIALIST", SwarmRole::Osint),
			("quant", SwarmRole::Quant),
			("financial_analyst", SwarmRole::Quant),
			("finance", SwarmRole::Quant),
			("defense", SwarmRole::Defense),
			("DEFENCE", SwarmRole::Defense),
			("military", SwarmRole::Defense),
			("cyber", SwarmRole::Cyber),
			("security", SwarmRole::Cyber),
			("drone", SwarmRole::Drone),
			("drone-warfare", SwarmRole::Drone),
			("uas", SwarmRole::Drone),
			("manufacturing", SwarmRole::Manufacturing),
			("industrial", SwarmRole::Manufacturing),
			("production", SwarmRole::Manufacturing),
			("ee", SwarmRole::Hardware),
			("geopolitical", SwarmRole::Geopolitics),
			("attorney", SwarmRole::Legal),
			("controller", SwarmRole::Cfo),
			("collector", SwarmRole::Collector),
			("cruise", SwarmRole::Missile),
			("weapons_manufacturer", SwarmRole::Industry),
			("loitering_munitions", SwarmRole::Loitering),
			("hunter_seeker", SwarmRole::Hunter),
			("aviation", SwarmRole::Aerial),
			("naval", SwarmRole::Maritime),
			("air_superiority", SwarmRole::AirSupremacy),
			("ground", SwarmRole::Land),
			("isr", SwarmRole::Surveillance),
			("ci", SwarmRole::Counterintel),
			("supply", SwarmRole::Logistics),
			("critical_infrastructure", SwarmRole::Infrastructure),
			("air_defence", SwarmRole::Defensive),
			("radar", SwarmRole::Radar),
			("underwater_acoustics", SwarmRole::Sonar),
			("low_observables", SwarmRole::Stealth),
			("rust", SwarmRole::Rust),
			("py", SwarmRole::Python),
			("firearms", SwarmRole::SmallArms),
			("ordnance", SwarmRole::Munitions),
			("tactical", SwarmRole::Tactics),
			("spacecraft", SwarmRole::Aerospace),
			("f2t2ea", SwarmRole::KillChain),
			("buildchain", SwarmRole::BuildChain),
			("factory_software", SwarmRole::ArsenalOs),
			("social_engineer", SwarmRole::Incentives),
			("firstprinciples", SwarmRole::FirstPrinciples),
		];
		for (raw, expected) in cases {
			let (name, role) = parse(Some(raw)).expect("known alias");
			assert_eq!(role, expected, "alias {raw}");
			assert_eq!(name, expected.as_str(), "canonical name for {raw}");
		}
	}

	#[test]
	fn rejects_unknown_non_empty_roles() {
		for raw in [
			"enginer",
			"polecatts",
			"convoy-leader",
			"scout",
			"RIG_LEADS",
		] {
			let err = parse(Some(raw)).expect_err("typo must not fall back to research");
			assert!(
				err.contains("unknown subagent role"),
				"unexpected error: {err}"
			);
		}
	}

	#[test]
	fn alias_table_stays_in_sync_with_swarm_role_parser() {
		for &(alias, role) in ROLE_ALIASES {
			assert_eq!(SwarmRole::parse(alias), role, "alias {alias}");
		}
	}

	#[test]
	fn convoy_blank_roles_default_to_polecat() {
		for raw in [None, Some(""), Some("   ")] {
			assert_eq!(
				parse_convoy(raw).expect("blank Convoy role stays valid"),
				SwarmRole::Polecat
			);
		}
	}

	#[test]
	fn convoy_accepts_canonical_roles_and_every_alias() {
		for &(alias, role) in ROLE_ALIASES {
			assert_eq!(
				parse_convoy(Some(alias)).expect("known Convoy role"),
				role,
				"alias {alias}"
			);
		}
		for &canonical in CANONICAL_ROLE_NAMES {
			let expected = SwarmRole::parse(canonical);
			assert_eq!(
				parse_convoy(Some(canonical)).expect("canonical Convoy role"),
				expected,
				"canonical {canonical}"
			);
		}
		assert_eq!(
			parse_convoy(Some(" ENGINEER ")).expect("case-insensitive alias"),
			SwarmRole::Polecat
		);
	}

	#[test]
	fn convoy_rejects_unknown_non_empty_roles() {
		for raw in [
			"enginer",
			"polecatts",
			"convoy-leader",
			"scout",
			"RIG_LEADS",
		] {
			let err =
				parse_convoy(Some(raw)).expect_err("typo must be rejected before creation");
			assert!(
				err.contains("unknown convoy task role"),
				"unexpected error: {err}"
			);
		}
	}

	#[test]
	fn canonical_names_are_exactly_the_parser_targets() {
		for &canonical in CANONICAL_ROLE_NAMES {
			assert!(
				ROLE_ALIASES.iter().any(|(alias, role)| {
					*alias == canonical && role.as_str() == canonical
				}),
				"canonical role `{canonical}` missing from alias table"
			);
		}
		for &(alias, role) in ROLE_ALIASES {
			assert!(
				CANONICAL_ROLE_NAMES.contains(&role.as_str()),
				"alias `{alias}` maps outside the canonical names"
			);
		}
	}

	#[test]
	fn role_predicates_express_routing_policy() {
		assert!(SwarmRole::Polecat.mutates_workspace());
		assert!(!SwarmRole::Polecat.can_orchestrate(0, 1));

		// Every role but the Polecat, which mutates and is asserted above.
		for role in SwarmRole::EVERY
			.iter()
			.filter(|role| **role != SwarmRole::Polecat)
		{
			let role = *role;
			assert!(
				!role.mutates_workspace(),
				"{role:?} must not get write tools/worktree"
			);
			assert_eq!(
				role.can_orchestrate(0, 1),
				matches!(role, SwarmRole::ConvoyLead | SwarmRole::RigLead)
			);
		}
	}
}
