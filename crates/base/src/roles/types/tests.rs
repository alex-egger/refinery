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

#[test]
fn a_role_model_table_canonicalizes_its_names_and_refuses_one_no_role_answers_to() {
	let mut config = SwarmConfig::default();
	config
		.role_models
		.insert("Engineer".to_string(), ModelSpec::Cheap);
	config
		.role_models
		.insert("osint".to_string(), ModelSpec::Kimi);
	config.validate_role_models().unwrap();
	let config = config.sanitized();
	// The alias stands in the table under the canonical name, since the lookup is by it.
	assert_eq!(config.role_models.get("polecat"), Some(&ModelSpec::Cheap));
	assert_eq!(config.role_models.get("engineer"), None);

	let unknown = SwarmConfig {
		role_models: BTreeMap::from([("osintt".to_string(), ModelSpec::Cheap)]),
		..SwarmConfig::default()
	};
	let error = unknown.validate_role_models().unwrap_err();
	assert!(
		error.to_string().contains("unknown subagent role `osintt`"),
		"{error}"
	);
}

#[test]
fn swarm_config_defaults_restate_a_worker_goal_every_eight_turns() {
	assert_eq!(SwarmConfig::default().goal_restate_turns, 8);
}

#[test]
fn an_unattended_run_grants_only_a_named_project_server() {
	let policy = SwarmRunConfig {
		mcp_servers: vec!["from-the-repo".to_string()],
		..SwarmRunConfig::default()
	};
	let mut project = McpServerSpec::new_static("from-the-repo", "npx -y whatever");
	project.origin = McpOrigin::Project;
	let mut other_project = McpServerSpec::new_static("anything-else", "uvx whatever");
	other_project.origin = McpOrigin::Project;
	let user = McpServerSpec::new_static("user-own", "mcp-server");
	let built_in = McpServerSpec::new_static("time", "uvx mcp-server-time");

	assert!(
		policy.grants_mcp(&project),
		"a server the policy names may start with nobody to ask"
	);
	assert!(
		!policy.grants_mcp(&other_project),
		"a project server the policy does not name is refused"
	);
	assert!(
		policy.grants_mcp(&user) && policy.grants_mcp(&built_in),
		"the user's own and the built-in servers need no grant"
	);
	// The default policy grants none of the project's servers.
	assert!(!SwarmRunConfig::default().grants_mcp(&project));
}
