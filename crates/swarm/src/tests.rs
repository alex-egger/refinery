use refinery_base::SwarmRole;

#[test]
fn the_tables_agree_and_no_name_is_listed_twice() {
	for role in SwarmRole::EVERY {
		let canonical = role.as_str();
		assert_eq!(SwarmRole::parse(canonical), *role, "{canonical}");
		assert!(
			refinery_base::role_launch::CANONICAL_ROLE_NAMES.contains(&canonical),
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
