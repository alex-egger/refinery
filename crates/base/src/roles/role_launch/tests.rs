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
			err.to_string().contains("unknown subagent role"),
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
		let err = parse_convoy(Some(raw)).expect_err("typo must be rejected before creation");
		assert!(
			err.to_string().contains("unknown convoy task role"),
			"unexpected error: {err}"
		);
	}
}

#[test]
fn canonical_names_are_exactly_the_parser_targets() {
	for &canonical in CANONICAL_ROLE_NAMES {
		assert!(
			ROLE_ALIASES
				.iter()
				.any(|(alias, role)| { *alias == canonical && role.as_str() == canonical }),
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
