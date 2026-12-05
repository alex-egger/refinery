//! Role parsing for delegated subagent launches and Convoy task creation.

use super::SwarmRole;

/// Accepted user-facing role names paired with their canonical launch role.
///
/// Shared by the strict delegate parser and the strict Convoy creation parser.
pub(crate) const ROLE_ALIASES: &[(&str, SwarmRole)] = &[
	("research", SwarmRole::Research),
	("polecat", SwarmRole::Polecat),
	("engineer", SwarmRole::Polecat),
	("worker", SwarmRole::Polecat),
	("impl", SwarmRole::Polecat),
	("convoy_lead", SwarmRole::ConvoyLead),
	("convoy-lead", SwarmRole::ConvoyLead),
	("lead", SwarmRole::ConvoyLead),
	("planner", SwarmRole::ConvoyLead),
	("rig_lead", SwarmRole::RigLead),
	("rig-lead", SwarmRole::RigLead),
	("epic_lead", SwarmRole::RigLead),
	("architect", SwarmRole::RigLead),
	("analyst", SwarmRole::Analyst),
	("data_analyst", SwarmRole::Analyst),
	("data-analyst", SwarmRole::Analyst),
	("analytics", SwarmRole::Analyst),
	("osint", SwarmRole::Osint),
	("osint_specialist", SwarmRole::Osint),
	("osint-specialist", SwarmRole::Osint),
	("quant", SwarmRole::Quant),
	("quant_analyst", SwarmRole::Quant),
	("quant-analyst", SwarmRole::Quant),
	("financial_analyst", SwarmRole::Quant),
	("financial-analyst", SwarmRole::Quant),
	("finance", SwarmRole::Quant),
	("defense", SwarmRole::Defense),
	("defense_specialist", SwarmRole::Defense),
	("defense-specialist", SwarmRole::Defense),
	("defence", SwarmRole::Defense),
	("military", SwarmRole::Defense),
	("cyber", SwarmRole::Cyber),
	("cyber_specialist", SwarmRole::Cyber),
	("cyber-specialist", SwarmRole::Cyber),
	("security", SwarmRole::Cyber),
	("drone", SwarmRole::Drone),
	("drone_warfare", SwarmRole::Drone),
	("drone-warfare", SwarmRole::Drone),
	("uas", SwarmRole::Drone),
	("manufacturing", SwarmRole::Manufacturing),
	("manufacturing_specialist", SwarmRole::Manufacturing),
	("manufacturing-specialist", SwarmRole::Manufacturing),
	("industrial", SwarmRole::Manufacturing),
	("production", SwarmRole::Manufacturing),
	("hardware", SwarmRole::Hardware),
	("hardware_engineer", SwarmRole::Hardware),
	("electrical", SwarmRole::Hardware),
	("electrical_engineer", SwarmRole::Hardware),
	("ee", SwarmRole::Hardware),
	("product_design", SwarmRole::Hardware),
	("practical_engineering", SwarmRole::Hardware),
	("geopolitics", SwarmRole::Geopolitics),
	("geopolitical", SwarmRole::Geopolitics),
	("geopolitical_analyst", SwarmRole::Geopolitics),
	("international_relations", SwarmRole::Geopolitics),
	("foreign_policy", SwarmRole::Geopolitics),
	("legal", SwarmRole::Legal),
	("law", SwarmRole::Legal),
	("lawyer", SwarmRole::Legal),
	("attorney", SwarmRole::Legal),
	("legal_analyst", SwarmRole::Legal),
	("cfo", SwarmRole::Cfo),
	("accounting", SwarmRole::Cfo),
	("accountant", SwarmRole::Cfo),
	("cfo_strategist", SwarmRole::Cfo),
	("controller", SwarmRole::Cfo),
	("corporate_finance", SwarmRole::Cfo),
];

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
];

fn canonical_role(raw: &str) -> Option<SwarmRole> {
	let normalized = raw.trim().to_ascii_lowercase();
	ROLE_ALIASES
		.iter()
		.find(|(alias, _)| *alias == normalized.as_str())
		.map(|(_, role)| *role)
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
				"unknown subagent role `{raw}`; expected research, polecat/engineer, convoy_lead, rig_lead, or a specialist: analyst, osint, quant, defense, cyber, drone, manufacturing, hardware, geopolitics, legal, cfo"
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
		format!("unknown convoy task role `{raw}`; expected research, polecat/engineer, convoy_lead, rig_lead, or a specialist: analyst, osint, quant, defense, cyber, drone, manufacturing, hardware, geopolitics, legal, cfo")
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

		for role in [
			SwarmRole::Research,
			SwarmRole::ConvoyLead,
			SwarmRole::RigLead,
			SwarmRole::Analyst,
			SwarmRole::Osint,
			SwarmRole::Quant,
			SwarmRole::Hardware,
			SwarmRole::Geopolitics,
			SwarmRole::Legal,
			SwarmRole::Cfo,
		] {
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
