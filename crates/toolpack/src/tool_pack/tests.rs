//! Tests for the tool packs.

use super::*;

#[test]
fn every_specialist_reads_the_kept_sources_and_none_writes() {
	for role in SwarmRole::EVERY.iter().filter(|role| role.is_specialist()) {
		let names = compiled_names(&pack(role.as_str(), 1, 4));
		for wanted in ["source_search", "source_open", "escalate_blocker"] {
			assert!(
				names.iter().any(|name| name == wanted),
				"{role:?} lacks {wanted}"
			);
		}
		for forbidden in [
			"write_file",
			"patch_lines",
			"delegate_task",
			"swarm_orchestrate",
		] {
			assert!(
				!names.iter().any(|name| name == forbidden),
				"{role:?} has {forbidden}"
			);
		}
	}
	// The collector searches and reads; adding to the library is not its call.
	let collector = compiled_names(&pack("collector", 1, 4));
	assert!(collector.iter().any(|name| name == "web_search"));
	assert!(!collector.iter().any(|name| name == "library_add"));
}

/// The run's own tools - the scratchpad and the loop log - are not a role's instruments:
/// every pack carries both, whatever the role reads or writes.
#[test]
fn every_pack_carries_the_run_memory_tools() {
	for role in SwarmRole::EVERY.iter() {
		let names = compiled_names(&pack(role.as_str(), 0, 4));
		for wanted in ["scratchpad", "ooda"] {
			assert!(
				names.iter().any(|name| name == wanted),
				"{} carries no {wanted}",
				role.as_str()
			);
		}
	}
}

/// `recall` is the read half of the notes: a bounded read with no key in its path, so every
/// hosted agent may look a decision or a method up, while `remember` stays with the session.
#[test]
fn every_pack_carries_the_read_half_of_the_notes() {
	for role in SwarmRole::EVERY.iter() {
		let names = compiled_names(&pack(role.as_str(), 0, 4));
		assert!(
			names.iter().any(|name| name == "recall"),
			"{} carries no recall",
			role.as_str()
		);
	}
}

/// The board is how a convoy talks: every pack carries `post` and `board`, whatever the role
/// reads or writes, so any worker can put a finding up and read what the others left.
#[test]
fn the_board_reaches_every_pack() {
	for role in SwarmRole::EVERY.iter() {
		let names = compiled_names(&pack(role.as_str(), 0, 4));
		for wanted in ["post", "board"] {
			assert!(
				names.iter().any(|name| name == wanted),
				"{} carries no {wanted}",
				role.as_str()
			);
		}
	}
}

/// `ask_worker` is a lead's instrument, beside the delegation tools it sits beside: the lead
/// pack carries it, and no worker's or specialist's does.
#[test]
fn the_ask_goes_to_the_lead_pack_only() {
	assert!(pack("lead", 0, 4).names.contains(&"ask_worker"));
	for role in ["polecat", "research"] {
		assert!(
			!pack(role, 0, 4).names.contains(&"ask_worker"),
			"{role} carries ask_worker"
		);
	}
	for role in SwarmRole::EVERY.iter().filter(|role| role.is_specialist()) {
		assert!(
			!pack(role.as_str(), 0, 4).names.contains(&"ask_worker"),
			"{} carries ask_worker",
			role.as_str()
		);
	}
}

#[test]
fn the_lookups_join_the_packs_they_were_built_for() {
	let has = |role: &str, name: &str| pack(role, 1, 4).names.contains(&name);
	for name in [
		"rdap_lookup",
		"cert_history",
		"host_profile",
		"ioc_extract",
		"ioc_check",
		"email_headers",
		"sanctions_check",
		"web_search",
	] {
		assert!(has("osint", name), "osint lacks {name}");
		assert!(has("counterintel", name), "counterintel lacks {name}");
	}
	for name in ["ioc_check", "host_profile"] {
		assert!(has("cyber", name), "cyber lacks {name}");
		assert!(
			!has("cyber", "ioc_extract"),
			"cyber reads its logs by other means"
		);
	}
	for role in ["geopolitics", "legal", "industry", "logistics"] {
		assert!(has(role, "sanctions_check"), "{role} lacks sanctions_check");
	}
	// The rest of the specialists gain theirs in the steps that build them.
	for role in ["defense", "drone", "missile", "analyst", "quant"] {
		assert!(!has(role, "sanctions_check"), "{role} has sanctions_check");
	}
}

#[test]
fn the_public_record_reaches_the_packs_that_read_it() {
	let has = |role: &str, name: &str| pack(role, 1, 4).names.contains(&name);
	// Every pack built on the defense documents gains the public record.
	for role in [
		"defense",
		"drone",
		"missile",
		"aerial",
		"maritime",
		"air_supremacy",
		"land",
		"surveillance",
		"loitering",
		"hunter",
		"defensive",
		"radar",
		"sonar",
		"stealth",
		"industry",
		"logistics",
	] {
		for name in [
			"contract_lookup",
			"congress_search",
			"govinfo_search",
			"crs_search",
		] {
			assert!(has(role, name), "{role} lacks {name}");
		}
	}
	for role in ["geopolitics", "legal", "infrastructure"] {
		for name in ["congress_search", "govinfo_search", "crs_search"] {
			assert!(has(role, name), "{role} lacks {name}");
		}
		assert!(
			!has(role, "contract_lookup"),
			"{role} reads awards by another route"
		);
	}
	assert!(has("cyber", "attack_lookup"), "cyber lacks attack_lookup");
	for role in [
		"osint",
		"counterintel",
		"analyst",
		"quant",
		"rust",
		"python",
		"aerospace",
	] {
		assert!(
			!has(role, "attack_lookup") && !has(role, "contract_lookup"),
			"{role} has a public-record tool it was not built for"
		);
	}
}

#[test]
fn the_lookups_reach_the_packs_that_read_them() {
	let has = |role: &str, name: &str| pack(role, 1, 4).names.contains(&name);
	assert!(
		has("cyber", "advisory_lookup"),
		"cyber lacks advisory_lookup"
	);
	assert!(has("geopolitics", "country_profile"));
	assert!(has("legal", "case_lookup"));
	assert!(has("cfo", "edgar_filing") && has("cfo", "xlsx_read"));
	assert!(
		!has("cfo", "datasheet_lookup"),
		"the books do not read parts"
	);
	assert!(has("industry", "edgar_filing") && has("industry", "country_profile"));
	assert!(
		!has("logistics", "edgar_filing"),
		"a supplier's filings are not asked here"
	);
	assert!(has("hardware", "datasheet_lookup"));
	for role in ["manufacturing", "quant"] {
		assert!(has(role, "spc_chart") && has(role, "xlsx_read"), "{role}");
	}
	assert!(has("analyst", "xlsx_read"));
	// Every pack built on the defense documents reads a country's indicators; the aviation
	// specialist runs on the hardware pack, and does not.
	for role in [
		"defense",
		"drone",
		"missile",
		"maritime",
		"air_supremacy",
		"land",
		"surveillance",
		"loitering",
		"hunter",
		"defensive",
		"radar",
		"sonar",
		"stealth",
		"small_arms",
		"munitions",
		"tactics",
		"logistics",
	] {
		assert!(has(role, "country_profile"), "{role} lacks country_profile");
	}
	for role in [
		"osint",
		"counterintel",
		"collector",
		"rust",
		"python",
		"small_arms",
		"munitions",
		"tactics",
		"aerospace",
		"kill_chain",
		"build_chain",
		"incentives",
		"first_principles",
	] {
		assert!(
			!has(role, "advisory_lookup")
				&& !has(role, "spc_chart")
				&& !has(role, "edgar_filing"),
			"{role} has a lookup it was not built for"
		);
	}
}

#[test]
fn the_matrix_reaches_the_packs_that_argue_an_assessment() {
	let has = |role: &str, name: &str| pack(role, 1, 4).names.contains(&name);
	for role in ["counterintel", "geopolitics", "hunter"] {
		assert!(has(role, "ach"), "{role} lacks ach");
	}
	for role in ["osint", "defense", "legal", "logistics", "collector"] {
		assert!(!has(role, "ach"), "{role} has ach");
	}
}

#[test]
fn the_feeds_and_sam_gov_reach_the_packs_that_read_them() {
	let has = |role: &str, name: &str| pack(role, 1, 4).names.contains(&name);
	// The feeds go where a picture of what is moving is wanted.
	for role in ["osint", "counterintel", "surveillance"] {
		assert!(
			has(role, "flight_track") && has(role, "ship_track"),
			"{role}"
		);
	}
	assert!(has("drone", "flight_track"), "drone lacks flight_track");
	assert!(
		!has("drone", "ship_track"),
		"a drone's question is not a vessel's position"
	);
	assert!(has("air_supremacy", "flight_track"));
	assert!(has("maritime", "ship_track") && has("logistics", "ship_track"));
	for role in [
		"land",
		"missile",
		"loitering",
		"hunter",
		"radar",
		"sonar",
		"stealth",
		"small_arms",
		"munitions",
		"tactics",
		"aerospace",
		"kill_chain",
		"build_chain",
		"arsenal_os",
		"incentives",
		"first_principles",
	] {
		assert!(
			!has(role, "flight_track") && !has(role, "ship_track"),
			"{role} reads no feed"
		);
	}
	// SAM.gov's key allows about ten calls a day, so it goes only where a solicitation, a
	// registration or an exclusion is read.
	for role in [
		"defense",
		"drone",
		"small_arms",
		"munitions",
		"logistics",
		"industry",
		"legal",
		"build_chain",
	] {
		assert!(has(role, "sam_lookup"), "{role} lacks sam_lookup");
	}
	for role in [
		"osint",
		"counterintel",
		"cyber",
		"analyst",
		"quant",
		"collector",
		"tactics",
		"aerospace",
		"kill_chain",
		"arsenal_os",
		"incentives",
		"first_principles",
	] {
		assert!(
			!has(role, "sam_lookup"),
			"{role} would spend the day's calls for nothing"
		);
	}
}

#[test]
fn the_dossier_reaches_the_packs_that_name_who_they_read_about() {
	let has = |role: &str, name: &str| pack(role, 1, 4).names.contains(&name);
	// The two packs whose reports name entities keep them, each held to its stored source.
	for role in ["counterintel", "geopolitics"] {
		for name in ["dossier_add", "dossier_link", "dossier_query"] {
			assert!(has(role, name), "{role} lacks {name}");
		}
	}
	// Nothing is inferred: the packs that only read keep no entities of their own.
	for role in ["osint", "defense", "cyber", "analyst", "collector"] {
		assert!(!has(role, "dossier_add"), "{role} has dossier_add");
		assert!(!has(role, "dossier_query"), "{role} has dossier_query");
	}
}

#[test]
fn the_host_audit_reads_the_machine_it_runs_on() {
	let has = |role: &str, name: &str| pack(role, 1, 4).names.contains(&name);
	// The blue team pack is the one that reads the host itself, and the lookups beside it
	// that say what a finding matches.
	for name in [
		"host_audit",
		"advisory_lookup",
		"attack_lookup",
		"ioc_extract",
		"ioc_check",
		"shell",
	] {
		assert!(has("blue_team", name), "blue_team lacks {name}");
	}
	// No other pack reads the machine wholesale: the audit is the blue team's instrument.
	for role in SwarmRole::EVERY.iter().filter(|role| role.is_specialist()) {
		if role.as_str() == "blue_team" {
			continue;
		}
		assert!(
			!has(role.as_str(), "host_audit"),
			"{} carries host_audit",
			role.as_str()
		);
	}
	assert!(
		!has("blue_team", "contract_lookup") && !has("blue_team", "sam_lookup"),
		"the blue team reads no federal record"
	);
	assert!(
		!has("blue_team", "write_file") && !has("blue_team", "patch_lines"),
		"the blue team changes nothing"
	);
}

fn pack(role: &str, depth: usize, max_depth: usize) -> CompiledToolPack {
	compile(&ToolPackRequest::new(role, depth, max_depth))
}

fn compiled_names(pack: &CompiledToolPack) -> Vec<String> {
	pack.names.iter().map(|name| (*name).to_string()).collect()
}

#[test]
fn equal_requests_compile_deterministically() {
	let first = ToolPackRequest::new(" ENGINEER ", 3, 4);
	let second = ToolPackRequest::new(" ENGINEER ", 3, 4);
	assert_eq!(first, second);
	assert_eq!(compile(&first), compile(&second));
}

#[test]
fn aliases_route_to_expected_packs() {
	for role in ["polecat", "engineer", " ENGINEER ", "worker", "impl"] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Polecat, "{role}");
	}
	for role in [
		"convoy_lead",
		"convoy-lead",
		"lead",
		"planner",
		"rig_lead",
		"rig-lead",
		"epic_lead",
		"architect",
	] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Lead, "{role}");
	}
	for role in ["research", "scout", "unknown", ""] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Research, "{role}");
	}
	for role in [
		"analyst",
		"data_analyst",
		"data-analyst",
		"analytics",
		" ANALYST ",
	] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Analyst, "{role}");
	}
	for role in ["osint", "osint_specialist", "osint-specialist"] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Osint, "{role}");
	}
	for role in [
		"quant",
		"quant_analyst",
		"quant-analyst",
		"financial_analyst",
		"financial-analyst",
		"finance",
	] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Quant, "{role}");
	}
	for role in [
		"defense",
		"defense_specialist",
		"defense-specialist",
		"defence",
		"military",
	] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Defense, "{role}");
	}
	for role in ["cyber", "cyber_specialist", "cyber-specialist", "security"] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Cyber, "{role}");
	}
	for role in ["drone", "drone_warfare", "drone-warfare", "uas"] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Drone, "{role}");
	}
	for role in [
		"manufacturing",
		"manufacturing_specialist",
		"manufacturing-specialist",
		"industrial",
		"production",
	] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Manufacturing, "{role}");
	}
	for role in [
		"hardware",
		"hardware_engineer",
		"electrical",
		"electrical_engineer",
		"ee",
		"product_design",
		"practical_engineering",
	] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Hardware, "{role}");
	}
	for role in [
		"geopolitics",
		"geopolitical",
		"geopolitical_analyst",
		"international_relations",
		"foreign_policy",
	] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Geopolitics, "{role}");
	}
	for role in ["legal", "law", "lawyer", "attorney", "legal_analyst"] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Legal, "{role}");
	}
	for role in [
		"cfo",
		"accounting",
		"accountant",
		"cfo_strategist",
		"controller",
		"corporate_finance",
	] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Cfo, "{role}");
	}
	for role in ["collector", " COLLECTOR "] {
		assert_eq!(pack(role, 0, 4).kind, ToolPackKind::Collector, "{role}");
	}
	// Every specialist since, by one alias each.
	for (alias, kind) in [
		("cruise", ToolPackKind::Missile),
		("weapons_manufacturer", ToolPackKind::Industry),
		("loitering_munitions", ToolPackKind::Loitering),
		("hunter_seeker", ToolPackKind::Hunter),
		("aviation", ToolPackKind::Aerial),
		("naval", ToolPackKind::Maritime),
		("air_superiority", ToolPackKind::AirSupremacy),
		("ground", ToolPackKind::Land),
		("isr", ToolPackKind::Surveillance),
		("ci", ToolPackKind::Counterintel),
		("supply", ToolPackKind::Logistics),
		("critical_infrastructure", ToolPackKind::Infrastructure),
		("air_defence", ToolPackKind::Defensive),
		("radar", ToolPackKind::Radar),
		("underwater_acoustics", ToolPackKind::Sonar),
		("low_observables", ToolPackKind::Stealth),
		("rust", ToolPackKind::Rust),
		("py", ToolPackKind::Python),
		("firearms", ToolPackKind::SmallArms),
		("ordnance", ToolPackKind::Munitions),
		("tactical", ToolPackKind::Tactics),
		("spacecraft", ToolPackKind::Aerospace),
		("f2t2ea", ToolPackKind::KillChain),
		("buildchain", ToolPackKind::BuildChain),
		("factory_software", ToolPackKind::ArsenalOs),
		("social_engineer", ToolPackKind::Incentives),
		("firstprinciples", ToolPackKind::FirstPrinciples),
		("blueteam", ToolPackKind::BlueTeam),
		("defender", ToolPackKind::BlueTeam),
		("soc", ToolPackKind::BlueTeam),
	] {
		assert_eq!(pack(alias, 0, 4).kind, kind, "{alias}");
	}
}

#[test]
fn depth_ceiling_demotes_orchestration_roles_only() {
	for role in ["rig_lead", "convoy_lead", "architect", "planner"] {
		assert_eq!(pack(role, 4, 4).kind, ToolPackKind::Research, "{role}");
		assert_eq!(pack(role, 5, 4).kind, ToolPackKind::Research, "{role}");
		assert_eq!(pack(role, 3, 4).kind, ToolPackKind::Lead, "{role}");
	}
	assert_eq!(pack("polecat", 4, 4).kind, ToolPackKind::Polecat);
	assert_eq!(pack("research", 4, 4).kind, ToolPackKind::Research);
	// A specialist at the depth ceiling keeps its own pack: it never orchestrates anyway.
	for role in SwarmRole::EVERY.iter().filter(|role| role.is_specialist()) {
		let name = role.as_str();
		assert_eq!(pack(name, 5, 4).kind, pack(name, 1, 4).kind, "{name}");
	}
}

#[test]
fn may_delegate_false_compiles_leads_to_the_research_pack() {
	for role in ["convoy_lead", "lead", "rig_lead", "architect", "planner"] {
		let compiled = compile(&ToolPackRequest::new(role, 1, 4).with_may_delegate(false));
		assert_eq!(compiled.kind, ToolPackKind::Research, "{role}");
		assert_eq!(compiled.names, pack("lead", 4, 4).names);

		let names = compiled_names(&compiled);
		for forbidden in ["delegate_task", "swarm_orchestrate", "write_file"] {
			assert!(
				!names.iter().any(|name| name == forbidden),
				"{role} with no delegation got {forbidden}"
			);
		}
		for required in ["read_file", "read_directory", "grep", "escalate_blocker"] {
			assert!(
				names.iter().any(|name| name == required),
				"{role} missing {required}"
			);
		}
	}

	// Other roles keep their legacy routing regardless of the policy flag.
	assert_eq!(
		compile(&ToolPackRequest::new("polecat", 1, 4).with_may_delegate(false)).kind,
		ToolPackKind::Polecat
	);
	assert_eq!(
		compile(&ToolPackRequest::new("research", 1, 4).with_may_delegate(true)).kind,
		ToolPackKind::Research
	);
	assert_eq!(
		compile(&ToolPackRequest::new("analyst", 1, 4).with_may_delegate(false)).kind,
		ToolPackKind::Analyst
	);
	assert_eq!(
		compile(&ToolPackRequest::new("cyber", 1, 4).with_may_delegate(false)).kind,
		ToolPackKind::Cyber
	);
	assert_eq!(
		pack("lead", 1, 4).kind,
		ToolPackKind::Lead,
		"legacy default"
	);
}
