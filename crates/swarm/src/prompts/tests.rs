//! Tests for the prompts the mayor and the specialists are given.

use super::*;

fn all_contracts() -> Vec<String> {
	let mut prompts = vec![orchestrator_system_prompt("base", &SwarmConfig::default())];
	for role in SwarmRole::EVERY {
		prompts.push(subagent_role_preamble(*role, 1, 4, true));
	}
	prompts
}

/// The table above is hand-written beside the one list, so a specialist added to the list
/// without a row there would escape every check it makes. This walks the list itself instead, so
/// a 41st specialist is held to the same contract as the first forty.
#[test]
fn every_specialist_in_the_one_list_carries_a_method_and_its_rules() {
	let specialists: Vec<SwarmRole> = SwarmRole::EVERY
		.iter()
		.copied()
		.filter(|role| role.is_specialist())
		.collect();
	assert_eq!(specialists.len(), 40, "the one list of specialists");
	for role in specialists {
		let prompt = subagent_role_preamble(role, 2, 4, true);
		assert!(prompt.contains("# Method"), "{role:?} carries a method");
		assert!(prompt.contains("escalate_blocker"), "{role:?}");
		assert!(prompt.contains("`source_open`"), "{role:?}");
		assert!(
			prompt.contains("waits for the user's approval"),
			"{role:?} is told its shell asks"
		);
		for absent in ["write_file", "delegate_task", "swarm_orchestrate"] {
			assert!(
				!prompt.contains(absent),
				"{role:?} must not mention `{absent}`"
			);
		}
	}
}

#[test]
fn specialists_get_their_method_and_no_write_or_delegation_tools() {
	for (role, method, first_tool) in [
		(SwarmRole::Analyst, DATA_ANALYSIS, "csv_profile"),
		(SwarmRole::Quant, QUANT_RESEARCH, "csv_profile"),
		(SwarmRole::Osint, OSINT_METHOD, "dns_lookup"),
		(SwarmRole::Defense, DEFENSE_ANALYSIS, "pdf_read"),
		(SwarmRole::Cyber, CYBER_REVIEW, "tls_cert"),
		(SwarmRole::Drone, DRONE_ANALYSIS, "pdf_read"),
		(SwarmRole::Manufacturing, PRODUCTION_ANALYSIS, "csv_profile"),
		(SwarmRole::Hardware, HARDWARE_DESIGN, "pdf_read"),
		(SwarmRole::Geopolitics, GEOPOLITICAL_ANALYSIS, "pdf_read"),
		(SwarmRole::Legal, LEGAL_ANALYSIS, "pdf_read"),
		(SwarmRole::Cfo, CFO_STRATEGY, "pdf_read"),
		(SwarmRole::Collector, COLLECTION, "web_search"),
		(SwarmRole::Missile, MISSILE_ANALYSIS, "pdf_read"),
		(SwarmRole::Industry, DEFENSE_INDUSTRY, "pdf_read"),
		(SwarmRole::Loitering, LOITERING_MUNITIONS, "web_search"),
		(SwarmRole::Hunter, HUNTER_SEEKER, "web_search"),
		(SwarmRole::Aerial, AERIAL_PLATFORMS, "pdf_read"),
		(SwarmRole::Maritime, MARITIME_ANALYSIS, "pdf_read"),
		(SwarmRole::AirSupremacy, COUNTERAIR_ANALYSIS, "pdf_read"),
		(SwarmRole::Land, LAND_WARFARE_ANALYSIS, "pdf_read"),
		(SwarmRole::Surveillance, ISR_ANALYSIS, "pdf_read"),
		(SwarmRole::Counterintel, CI_ANALYSIS, "web_search"),
		(SwarmRole::Logistics, LOGISTICS_ANALYSIS, "csv_profile"),
		(
			SwarmRole::Infrastructure,
			INFRASTRUCTURE_ANALYSIS,
			"sanctions_check",
		),
		(SwarmRole::Defensive, DEFENSIVE_SYSTEMS, "web_search"),
		(SwarmRole::Radar, RADAR_ANALYSIS, "web_search"),
		(SwarmRole::Sonar, SONAR_ANALYSIS, "web_search"),
		(SwarmRole::Stealth, LOW_OBSERVABLES, "web_search"),
		(SwarmRole::Rust, RUST_REVIEW, "cargo_check"),
		(SwarmRole::Python, PYTHON_REVIEW, "pytest"),
		(SwarmRole::SmallArms, SMALL_ARMS_ANALYSIS, "library_search"),
		(SwarmRole::Munitions, MUNITIONS_ANALYSIS, "xlsx_read"),
		(SwarmRole::Tactics, TACTICS_ANALYSIS, "web_search"),
		(SwarmRole::KillChain, KILL_CHAIN_ANALYSIS, "web_search"),
		(SwarmRole::BuildChain, BUILD_CHAIN_ANALYSIS, "sam_lookup"),
		(SwarmRole::ArsenalOs, ARSENAL_OS_ANALYSIS, "spc_chart"),
		(SwarmRole::Incentives, INCENTIVES_ANALYSIS, "email_headers"),
		(
			SwarmRole::FirstPrinciples,
			FIRST_PRINCIPLES_ENGINEERING,
			"cargo_check",
		),
		(SwarmRole::BlueTeam, HOST_INTEGRITY, "host_audit"),
		(
			SwarmRole::Aerospace,
			AEROSPACE_ENGINEERING,
			"datasheet_lookup",
		),
	] {
		let prompt = subagent_role_preamble(role, 2, 4, true);
		assert!(prompt.contains("Depth 2/4"), "{role:?}");
		assert!(prompt.contains("escalate_blocker"), "{role:?}");
		assert!(prompt.contains(first_tool), "{role:?}");
		assert!(
			prompt.contains(refinery_skills::parse_skill(method).unwrap().body),
			"{role:?} carries its method"
		);
		assert!(prompt.contains("waits for the user's approval"), "{role:?}");
		assert!(
			prompt.contains("`source_open`"),
			"{role:?} reads a stored source"
		);
		for absent in [
			"write_file",
			"delegate_task",
			"swarm_orchestrate",
			"---\nname:",
		] {
			assert!(
				!prompt.contains(absent),
				"{role:?} must not mention `{absent}`"
			);
		}
	}
	let analyst = subagent_role_preamble(SwarmRole::Analyst, 1, 4, false);
	assert!(
		!analyst.contains("docs_search"),
		"the analyst pack has no docs_search"
	);
	assert!(subagent_role_preamble(SwarmRole::Quant, 1, 4, false).contains("docs_search"));
}

/// A specialist is told of a tool only when its pack holds it.
#[test]
fn a_specialist_is_told_only_of_tools_its_pack_holds() {
	use crate::delegate::pack_server;
	use refinery_toolpack::ROOT_NATIVE_TOOL_NAMES;
	for role in SwarmRole::EVERY {
		let Some(said) = specialist(*role) else {
			continue;
		};
		let server = pack_server(role.as_str(), 1, 4);
		let snapshot = server.snapshot();
		let held: Vec<&str> = snapshot.names().collect();
		// The preamble and the method name their tools in backticks.
		for (from, text) in [("preamble", said.tools), ("method", said.method)] {
			for said in text.split('`').skip(1).step_by(2) {
				// A call is named by its first word: `skill load budget-walk` needs `skill`.
				let name = said.split_whitespace().next().unwrap_or_default();
				if ROOT_NATIVE_TOOL_NAMES.contains(&name) {
					assert!(
						held.contains(&name),
						"{}'s {from} names `{name}`, which its pack lacks",
						role.as_str()
					);
				}
			}
		}
	}
}

#[test]
fn prompts_never_advertise_nonexistent_actions() {
	for prompt in all_contracts() {
		let lowered = prompt.to_ascii_lowercase();
		for stale in [
			"create_convoy",
			"claim_wave",
			"report_done",
			"report_blocked",
			"molty",
			"apply_formula",
			"run_refinery",
		] {
			assert!(
				!lowered.contains(stale),
				"stale action `{stale}` leaked into prompt: {prompt}"
			);
		}
	}
}

#[test]
fn lead_prompts_use_registered_delegation_and_orchestration_actions() {
	for role in [SwarmRole::RigLead, SwarmRole::ConvoyLead] {
		let prompt = subagent_role_preamble(role, 1, 4, false);
		for api in [
			"delegate_task(action: 'list' | 'status' | 'result')",
			"swarm_orchestrate(action: 'list' | 'show' | 'escalations' | 'health')",
			"escalate_blocker",
		] {
			assert!(prompt.contains(api), "{role:?} prompt missing `{api}`");
		}
		assert!(
			!prompt.contains("write_file"),
			"{role:?} must not edit source"
		);
	}
	let convoy_lead = subagent_role_preamble(SwarmRole::ConvoyLead, 1, 4, false);
	assert!(convoy_lead.contains("action: 'create' | 'formula'"));
	assert!(convoy_lead.contains("action: 'dispatch' | 'refinery'"));
	assert!(convoy_lead.contains("auto_refinery"));
}

#[test]
fn polecat_prompt_states_harness_owned_commit_and_lifecycle() {
	let prompt = subagent_role_preamble(SwarmRole::Polecat, 2, 4, true);
	for required in [
		"isolated worktree",
		"touch_paths",
		"cargo_verify",
		"automatically commits",
		"escalate_blocker",
	] {
		assert!(
			prompt.contains(required),
			"Polecat prompt missing `{required}`"
		);
	}
	assert!(!prompt.contains("delegate_task"));
	assert!(!prompt.contains("swarm_orchestrate"));
}

#[test]
fn compressed_mayor_contract_keeps_mandatory_semantics_and_byte_budget() {
	/// The contract's size before its prose was made terse.
	const PRECOMPRESSION_BYTES: usize = 4774;
	/// What the terse prose came to, with twelve specialists in its roster: the ceiling it held.
	const TERSE_BYTES: usize = 2912;
	/// What the names added to the roster cost, by which the ceiling was re-based: the eleven
	/// of the first batch, the four asked for on 2026-12-06 after them, the two asked
	/// for on 2026-12-05 after those, and `blue_team`, asked for on 2026-12-06.
	const ROSTER_BYTES: usize = 258;
	let contract = MAYOR_SYSTEM_PROMPT;
	let ratio = contract.len() * 100 / PRECOMPRESSION_BYTES;
	assert!(
		ratio >= 45,
		"Mayor contract is only {ratio}% of its original size"
	);
	let ceiling = TERSE_BYTES + ROSTER_BYTES;
	assert!(
		contract.len() <= ceiling,
		"Mayor contract is {} bytes; the ceiling is {ceiling}",
		contract.len()
	);
	let lowered = contract.to_ascii_lowercase();
	for required in [
		"meta-orchestrator",
		"depth 0",
		"cargo tools",
		"line#hash",
		"engineer",
		"worker",
		"impl",
		"convoy-lead",
		"epic_lead",
		"architect",
		"max_depth",
		"no write",
		"escalate_blocker",
		"delegate_task",
		"swarm_orchestrate",
		"scheduler_action",
		"auto_refinery",
		"convoys.json",
		"memory-only",
		"mutations/json",
		"running",
		"generation fences",
		"auto-dispatch",
		"loop/task-<id>",
		"out-of-scope",
		"cargo_verify",
		".loop-worktrees/_refinery",
		"dirty host",
		"stash/reset/rewrite",
		"loop/refinery",
		"acceptance_filter",
		"cargo_test(filter)",
		"depends_on",
		"touch_paths",
		"workspace_diff",
		"resolve_escalation",
		"scout",
		"disjoint",
		"monitor",
	] {
		assert!(
			lowered.contains(&required.to_ascii_lowercase()),
			"missing `{required}`"
		);
	}
	assert!(lowered.contains("`config`/`prune` mayor-only"));
	println!(
		"Mayor contract: {PRECOMPRESSION_BYTES} -> {} bytes ({ratio}%), ceiling {ceiling}",
		contract.len()
	);
}

/// A standard startup carries the note that says how to switch and not the contract itself:
/// the roughly 790 tokens bind only the sessions that go mayor, and the contract is put into
/// the preamble at the switch, where compaction cannot drop it.
#[test]
fn the_standard_prompt_says_how_to_switch_and_not_the_contract() {
	let standard = orchestrator_system_prompt("base", &SwarmConfig::default());
	assert!(
		!standard.contains(MAYOR_SYSTEM_PROMPT),
		"a standard session must not carry the Mayor contract"
	);
	assert!(
		standard.contains("mode: 'mayor'"),
		"the standard prompt must say how to switch"
	);

	let mayor = SwarmConfig {
		mode: OrchestratorMode::Mayor,
		..SwarmConfig::default()
	};
	let prompt = orchestrator_system_prompt("base", &mayor);
	assert!(
		prompt.contains(MAYOR_SYSTEM_PROMPT),
		"a mayor session carries the contract as before"
	);
	assert!(prompt.contains("Startup mode: `mayor`"));
}
