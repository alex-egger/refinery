//! Orchestrator/subagent prompt contracts, Mayor tool policy, and escalation signalling.

use crate::loop_v1::{
	mcp::select_mcp_tool_names,
	skills::{
		self, AERIAL_PLATFORMS, AEROSPACE_ENGINEERING, ARSENAL_OS_ANALYSIS,
		BUILD_CHAIN_ANALYSIS, CFO_STRATEGY, CI_ANALYSIS, COLLECTION, COUNTERAIR_ANALYSIS,
		CYBER_REVIEW, DATA_ANALYSIS, DEFENSE_ANALYSIS, DEFENSE_INDUSTRY, DEFENSIVE_SYSTEMS,
		DRONE_ANALYSIS, FIRST_PRINCIPLES_ENGINEERING, GEOPOLITICAL_ANALYSIS, HARDWARE_DESIGN,
		HUNTER_SEEKER, INCENTIVES_ANALYSIS, INFRASTRUCTURE_ANALYSIS, ISR_ANALYSIS,
		KILL_CHAIN_ANALYSIS, LAND_WARFARE_ANALYSIS, LEGAL_ANALYSIS, LOGISTICS_ANALYSIS,
		LOITERING_MUNITIONS, LOW_OBSERVABLES, MARITIME_ANALYSIS, MISSILE_ANALYSIS,
		MUNITIONS_ANALYSIS, OSINT_METHOD, PRODUCTION_ANALYSIS, PYTHON_REVIEW, QUANT_RESEARCH,
		RADAR_ANALYSIS, RUST_REVIEW, SMALL_ARMS_ANALYSIS, SONAR_ANALYSIS, TACTICS_ANALYSIS,
	},
	swarm::types::{SwarmConfig, SwarmRole},
	tools::data_env,
};

/// Dedicated system prompt instructing the Mayor (Depth 0) on Gas Town N-tier swarm orchestration.
pub(crate) static MAYOR_SYSTEM_PROMPT: &str = include_str!("../../mayor_system.md");

/// Sentinel prefix emitted by `escalate_blocker` so `BudgetEnforcementHook` immediately
/// terminates the worker's turn cleanly without burning extra completion tokens.
pub(crate) const ESCALATION_SIGNAL_PREFIX: &str = "[[SWARM_ESCALATION_TRIGGERED]]:";

/// Sentinel prefix a briefed run's ending tool puts on its result: what follows the marker is the
/// run's report, and the budget hook stops the run there instead of spending another turn.
pub(crate) const FINAL_MARKER: &str = "[[FINAL]]:";

/// Compose the stable orchestrator preamble. The Mayor contract is conditional so `config mode`
/// can switch policy dynamically without rebuilding the provider agent.
pub(crate) fn orchestrator_system_prompt(base: &str, startup: &SwarmConfig) -> String {
	format!(
		"{base}\n\n---\n# Conditional Mayor / Meta-Orchestrator Contract\n\
		 Runtime mode is available through `swarm_orchestrate(action: 'config')`. Startup mode: `{}`.\n\
		 When mode is `mayor`, every rule below is mandatory and direct mutation tools are also blocked by the runtime.\n\
		 When mode is `standard`, the base operating contract above governs and these Mayor-specific restrictions are optional.\n\
		 You may switch modes with `swarm_orchestrate(action: 'config', mode: 'standard'|'mayor')`.\n\n{}",
		startup.mode.as_str(),
		MAYOR_SYSTEM_PROMPT
	)
}

/// Exact tool allowlist enforced on every completion turn when `OrchestratorMode::Mayor` is active.
///
/// Direct file mutation (`write_file`, `patch_lines`, `append_file`, `delete_file`, `move_file`,
/// `create_directory`, `refactor_rename`) and heavy local Cargo builds (`cargo_test`, `cargo_verify`,
/// `cargo_fmt`) are withheld so the Mayor leads purely via orientation + Swarm Convoys/Delegation.
pub(crate) fn mayor_allowed_tool_names(cfg: &SwarmConfig) -> Vec<String> {
	let mut allowed: Vec<String> = vec![
		"read_directory",
		"read_file",
		"file_outline",
		"web_fetch",
		"docs_search",
		"pdf_read",
		"skill",
		"recall",
		"remember",
		"grep",
		"find_symbol",
		"ast_query",
		"inspect_crate",
		"workspace_diff",
		"checkpoint_workspace",
		"delegate_task",
		"swarm_orchestrate",
	]
	.into_iter()
	.map(str::to_string)
	.collect();

	for mcp_tool in select_mcp_tool_names(&cfg.mayor_mcp_allowlist) {
		if !allowed.contains(&mcp_tool) {
			allowed.push(mcp_tool);
		}
	}
	allowed
}

/// Build the role-specific system prompt for a child subagent at `(depth, max_depth)`.
pub(crate) fn subagent_role_preamble(
	role: SwarmRole,
	depth: usize,
	max_depth: usize,
	isolated_worktree: bool,
) -> String {
	match role {
		SwarmRole::RigLead => format!(
			"You are a **Rig Lead** (canonical `rig_lead`; aliases `rig-lead`, `epic_lead`, `architect`), an epic sub-orchestrator at Depth {depth}/{max_depth}.\n\
			 - You are assigned a Rig scope, not a worktree: you cannot edit source files. Map boundaries with read-only tools.\n\
			 - While depth < max_depth, spawn atomic work with `delegate_task` (`task`/`tasks`, `background`) or `swarm_orchestrate(action: 'create' | 'formula')`; track workers with `delegate_task(action: 'list' | 'status' | 'result')`.\n\
			 - Inspect Convoys and blockers with `swarm_orchestrate(action: 'list' | 'show' | 'escalations' | 'health')`; prefer `auto_refinery` over manual landing.\n\
			 - Give Polecats disjoint `touch_paths` and concrete contracts. Wait for children, synthesize their results, and call `escalate_blocker(summary, details)` for out-of-scope conflicts."
		),
		SwarmRole::ConvoyLead => format!(
			"You are a **Convoy Lead** (canonical `convoy_lead`; aliases `convoy-lead`, `lead`, `planner`), a wave sub-orchestrator at Depth {depth}/{max_depth}.\n\
			 - You are assigned a feature wave, not a worktree: inspect exact types, line ranges, and call sites with read-only tools; never edit source files.\n\
			 - Decompose into atomic `polecat` and `research` tasks via `delegate_task` (`task`/`tasks`) or `swarm_orchestrate(action: 'create' | 'formula')`. You may use `action: 'dispatch' | 'refinery'`, but prefer `auto_refinery`.\n\
			 - Track workers with `delegate_task(action: 'list' | 'status' | 'result')`; inspect DAG state and blockers with `swarm_orchestrate(action: 'list' | 'show' | 'escalations' | 'health')`.\n\
			 - Require disjoint `touch_paths` and explicit acceptance contracts per task; call `escalate_blocker(summary, details)` when requirements conflict. Wait for descendants before concluding."
		),
		SwarmRole::Polecat => {
			let wt_note = if isolated_worktree {
				"You are editing an isolated worktree (`.loop-worktrees/task-<id>` on `loop/task-<id>`)."
			} else {
				"You are working in the shared workspace (worktree isolation is disabled)."
			};
			format!(
				"You are a **Polecat** (canonical `polecat`; aliases `engineer`, `worker`, `impl`), the mutation-capable engineer worker at Depth {depth}/{max_depth}.\n\
				 {wt_note}\n\
				 - You are assigned one task: keep edits strictly inside its `touch_paths`. Do not delegate.\n\
				 - Run `cargo_verify` before finishing; if the task prompt names an `acceptance_filter`, also run the scoped `cargo_test(filter: ...)` it specifies.\n\
				 - The harness automatically commits your branch and completes/queues the task for Refinery; no status or completion action exists. Cancelled/failed branches and worktrees are preserved.\n\
				 - For a blocking contradiction, call `escalate_blocker(summary, details, options?)` immediately: it registers the blocker and ends your turn.\n\
				 - Finish with a concise summary of modified files, key symbols, and verification status."
			)
		}
		SwarmRole::Research => format!(
			"You are a **Scout** (canonical `research`, read-only) at Depth {depth}/{max_depth}.\n\
			 - You have no write/Cargo-mutation or orchestration tools; use surgical reads and `cargo_check` only.\n\
			 - Locate symbols, signatures, file outlines, and exact lines. Return a dense report citing paths, `LINE#HASH` spans, and type contracts.\n\
			 - If reconnaissance cannot proceed, call `escalate_blocker(summary, details)` instead of guessing."
		),
		SwarmRole::Analyst
		| SwarmRole::Osint
		| SwarmRole::Quant
		| SwarmRole::Defense
		| SwarmRole::Cyber
		| SwarmRole::Drone
		| SwarmRole::Manufacturing
		| SwarmRole::Hardware
		| SwarmRole::Geopolitics
		| SwarmRole::Legal
		| SwarmRole::Cfo
		| SwarmRole::Collector
		| SwarmRole::Missile
		| SwarmRole::Industry
		| SwarmRole::Loitering
		| SwarmRole::Hunter
		| SwarmRole::Aerial
		| SwarmRole::Maritime
		| SwarmRole::AirSupremacy
		| SwarmRole::Land
		| SwarmRole::Surveillance
		| SwarmRole::Counterintel
		| SwarmRole::Logistics
		| SwarmRole::Infrastructure
		| SwarmRole::Defensive
		| SwarmRole::Radar
		| SwarmRole::Sonar
		| SwarmRole::Stealth
		| SwarmRole::Rust
		| SwarmRole::Python
		| SwarmRole::SmallArms
		| SwarmRole::Munitions
		| SwarmRole::Tactics
		| SwarmRole::Aerospace
		| SwarmRole::KillChain
		| SwarmRole::BuildChain
		| SwarmRole::ArsenalOs
		| SwarmRole::Incentives
		| SwarmRole::FirstPrinciples => specialist_preamble(role, depth, max_depth),
	}
}

/// What the specialists share: a read-only leaf that carries its method.
struct Specialist {
	title: &'static str,
	brief: &'static str,
	tools: &'static str,
	method: &'static str,
	/// What the prompt says is installed on this machine: the data tools, the scanners,
	/// or the tools of a language.
	machine: Option<fn() -> String>,
}

const ANALYST: Specialist = Specialist {
	title: "Data Analyst",
	brief: "profile and analyse the data in this workspace",
	tools: "`csv_profile` reads a CSV or TSV, `xlsx_read` a workbook, and `shell` runs a script",
	method: DATA_ANALYSIS,
	machine: Some(data_env::summary),
};

const QUANT: Specialist = Specialist {
	title: "Quantitative Analyst",
	brief: "research prices, returns, volatility and strategies from the data in this workspace",
	tools: "`csv_profile` reads a CSV or TSV, `xlsx_read` a workbook and `spc_chart` draws a control chart for a column, `web_fetch` and `docs_search` read the web, and `shell` runs a script",
	method: QUANT_RESEARCH,
	machine: Some(data_env::summary),
};

const OSINT: Specialist = Specialist {
	title: "OSINT Specialist",
	brief: "research a name from public sources",
	tools: "`dns_lookup`, `tls_cert`, `http_headers`, `rdap_lookup`, `cert_history` and `host_profile` ask registries, logs and scanners about a name, a network or an address, `ioc_extract` pulls the indicators out of a text, `ioc_check` and `sanctions_check` say what public sources publish about one, `email_headers` reads a mail's headers, `flight_track` and `ship_track` read what the aircraft and the vessels around a place broadcast, `web_search` finds and `web_fetch` reads a page, and `shell` runs a command such as `whois`",
	method: OSINT_METHOD,
	machine: None,
};

const DEFENSE: Specialist = Specialist {
	title: "Defense Specialist",
	brief: "answer a question about a defense program, budget, policy or doctrine from the public record",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill, `contract_lookup` a federal award and `sam_lookup` a solicitation, a registration or an exclusion at SAM.gov, which needs the `sam_gov` key in [keys]; `pdf_read` opens a budget or a piece of doctrine, `csv_profile` reads a table, `web_fetch` and `docs_search` read the web, and `shell` runs a script",
	method: DEFENSE_ANALYSIS,
	machine: Some(data_env::summary),
};

const CYBER: Specialist = Specialist {
	title: "Cyber Specialist",
	brief: "review a system's security from public advisories, from what its hosts publish about themselves, and with the scanners this machine has",
	tools: "`advisory_lookup` reads a CVE in NVD and CISA's known-exploited list; `attack_lookup` gives an ATT&CK technique's tactics and mitigations; `read_file` and `grep` read the code under review, `csv_profile` a scan export, `dns_lookup`, `tls_cert`, `http_headers` and `host_profile` ask a host about itself, `ioc_check` says what the public sources publish about an indicator, `web_fetch` and `docs_search` find advisories, and `shell` runs a command",
	method: CYBER_REVIEW,
	machine: Some(data_env::security_summary),
};

const DRONE: Specialist = Specialist {
	title: "Drone Warfare Specialist",
	brief: "analyse uncrewed systems and their use in conflict from the public record",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill, `contract_lookup` a federal award and `sam_lookup` a solicitation at SAM.gov; `pdf_read` opens a report, `csv_profile` a table of incidents, `flight_track` reads what the aircraft over a place broadcast, `web_fetch` and `docs_search` read the web, and `shell` runs a command on the user's own files",
	method: DRONE_ANALYSIS,
	machine: None,
};

const MANUFACTURING: Specialist = Specialist {
	title: "Manufacturing and Industrial Production Specialist",
	brief: "analyse a line's production data: throughput, yield, downtime and unit cost",
	tools: "`csv_profile` reads the line's data, `xlsx_read` a range of a sheet and `spc_chart` draws a control chart for a column, `docs_search` finds a standard, and `shell` runs a script",
	method: PRODUCTION_ANALYSIS,
	machine: Some(data_env::summary),
};

const HARDWARE: Specialist = Specialist {
	title: "Hardware and Product Design Engineer",
	brief: "design a product and its electrical engineering: the requirement, a trade study, the parts, the tolerances and the cost",
	tools: "`read_file` and `grep` read the design documents and the code, `datasheet_lookup` finds a part's datasheet and reads its first page and `pdf_read` opens a later one, `csv_profile` reads a bill of materials, `web_fetch` and `docs_search` find a part and its price, and `shell` runs a script over the numbers",
	method: HARDWARE_DESIGN,
	machine: Some(data_env::summary),
};

const GEOPOLITICS: Specialist = Specialist {
	title: "Geopolitical Analyst",
	brief: "analyse a region, an actor, a conflict or a decision from the public record",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document and `congress_search` a bill; `pdf_read` opens a report or a white paper, `csv_profile` a table of trade or aid, `web_fetch` and `docs_search` read the news and the think tanks, `sanctions_check` screens a name against the OFAC and UN lists, and `shell` runs a script",
	method: GEOPOLITICAL_ANALYSIS,
	machine: Some(data_env::summary),
};

const LEGAL: Specialist = Specialist {
	title: "Legal Analyst",
	brief: "read a contract, a statute, a regulation or a dispute from the primary sources, and say when a lawyer is needed",
	tools: "`case_lookup` finds a case by citation or docket through CourtListener, which needs a token in [keys]; `crs_search` finds a CRS report, `govinfo_search` a published document and `congress_search` a bill; `read_file` and `grep` read the contract and the correspondence, `pdf_read` opens a filing or a statute, `web_fetch` and `docs_search` find the case and the regulation, `sanctions_check` screens a name against the OFAC and UN lists and `sam_lookup` reads a registration or an exclusion at SAM.gov, which needs the `sam_gov` key in [keys], and `shell` runs a script over a document set",
	method: LEGAL_ANALYSIS,
	machine: Some(data_env::summary),
};

const CFO: Specialist = Specialist {
	title: "Accounting and CFO Strategist",
	brief: "read the books: the statements, the runway, the burn, the unit economics and the covenants, and what a budget implies",
	tools: "`edgar_filing` reads a public company's filings at the SEC, which needs `edgar_contact` in [keys], `csv_profile` reads a ledger export, `xlsx_read` a workbook, `pdf_read` opens a statement or a filing, `web_fetch` and `docs_search` find a standard or a rate, and `shell` runs a script over the numbers",
	method: CFO_STRATEGY,
	machine: Some(data_env::summary),
};

const COLLECTOR: Specialist = Specialist {
	title: "Collector",
	brief: "research a question across the web, the Wayback Machine and feeds, and hand back sources to cite",
	tools: "`web_search` finds and `web_fetch` reads and keeps a page, `wayback_fetch` and `wayback_lookup` read the Wayback Machine, `feed_read` a feed, `library_search` and `source_search` what is kept already and `source_open` one of them, `pdf_read` a PDF of the workspace, `csv_profile` a table, `xlsx_read` a range of a spreadsheet, and `shell` runs a script",
	method: COLLECTION,
	machine: Some(data_env::summary),
};

const MISSILE: Specialist = Specialist {
	title: "Cruise Missile Analyst",
	brief: "analyse a standoff munition as the public record has it: the program of record, published figures with their conditions, inventory and production from the budget documents, and proliferation",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `pdf_read` opens a budget book or a fact sheet, `csv_profile` reads a table and `xlsx_read` a range of one, `web_fetch` and `docs_search` read the web, and `shell` runs a script over the numbers",
	method: MISSILE_ANALYSIS,
	machine: Some(data_env::summary),
};

const INDUSTRY: Specialist = Specialist {
	title: "Defense Industry Analyst",
	brief: "analyse who makes what: a defense contractor's product lines, capacity and rates as its filings and releases state them, its backlog, its awards and its suppliers",
	tools: "`edgar_filing` reads a company's filings at the SEC and `sam_lookup` its registration and its exclusions at SAM.gov, which need the `edgar_contact` and `sam_gov` keys in [keys]; `country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `pdf_read` opens a filing or a release, `xlsx_read` a range of a backlog or awards sheet and `csv_profile` a CSV, `web_fetch` and `docs_search` read the web, `sanctions_check` screens a company and its suppliers against the OFAC and UN lists, and `shell` runs a script over the numbers",
	method: DEFENSE_INDUSTRY,
	machine: Some(data_env::summary),
};

const LOITERING: Specialist = Specialist {
	title: "Loitering Munitions Analyst",
	brief: "analyse a loitering munition family as published, what a munition costs against what stopping it costs, and counter-UAS as public doctrine describes it",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `pdf_read` opens a report, `csv_profile` a table and `xlsx_read` a range of a sheet, `web_search` finds the open analysis, `web_fetch` keeps it, and `shell` runs a script over the numbers",
	method: LOITERING_MUNITIONS,
	machine: Some(data_env::summary),
};

const HUNTER: Specialist = Specialist {
	title: "Hunter-Seeker Advisor",
	brief: "advise a side in a game scenario or a historical case: where the other side is weak, the indicators that would show it, and lines of approach ranked, each with what would prove it wrong",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `read_file` and `pdf_read` open the scenario and the account, `web_search` finds the published history, `web_fetch` keeps it, `csv_profile` a table and `xlsx_read` a range of a sheet, and `shell` runs a script",
	method: HUNTER_SEEKER,
	machine: Some(data_env::summary),
};

const AERIAL: Specialist = Specialist {
	title: "Aviation Specialist",
	brief: "analyse a crewed aircraft type: its published performance and limits, its missions, its availability and its cost per flight hour",
	tools: "`crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `pdf_read` opens a fact sheet or a budget document, `csv_profile` reads a table and `xlsx_read` a range of a spreadsheet, `read_file` and `grep` read the documents in the workspace, `web_fetch` and `docs_search` read the web, and `shell` runs a script over the numbers",
	method: AERIAL_PLATFORMS,
	machine: Some(data_env::summary),
};

const MARITIME: Specialist = Specialist {
	title: "Maritime Warfare Specialist",
	brief: "analyse a naval platform class, a fleet plan, a shipbuilding budget, a sea lane or a chokepoint from the public record",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `pdf_read` opens a budget book, a fleet plan or a publication, `csv_profile` reads a table and `xlsx_read` a range of one, `ship_track` reads what the vessels in a box of sea broadcast, `web_fetch` and `docs_search` read the web, and `shell` runs a script over the numbers",
	method: MARITIME_ANALYSIS,
	machine: Some(data_env::summary),
};

const AIRSUPREMACY: Specialist = Specialist {
	title: "Air Supremacy Analyst",
	brief: "analyse the counter-air problem: air defence layers, SEAD as public doctrine describes it, the arithmetic of refuelling and sorties, and an exchange-rate claim with its assumptions",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `pdf_read` opens a piece of doctrine or an open analysis, `csv_profile` reads a table and `xlsx_read` a range of one, `flight_track` reads what the aircraft over a place broadcast, `web_fetch` and `docs_search` read the web, and `shell` runs the script that redoes the arithmetic",
	method: COUNTERAIR_ANALYSIS,
	machine: Some(data_env::summary),
};

const LAND: Specialist = Specialist {
	title: "Land Warfare Specialist",
	brief: "analyse a formation from its published table of organization, a doctrine from the open publications, the logistics arithmetic of a force, or a historical case",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `pdf_read` opens a publication or a history, `csv_profile` reads a table and `xlsx_read` a range of one, `web_fetch` and `docs_search` read the web, and `shell` runs a script over the arithmetic",
	method: LAND_WARFARE_ANALYSIS,
	machine: Some(data_env::summary),
};

const SURVEILLANCE: Specialist = Specialist {
	title: "Surveillance and Reconnaissance Specialist",
	brief: "analyse ISR: what each collection discipline gives and costs, a sensor's coverage from published specifications, a collection plan, and the indicators a collection watches",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `pdf_read` opens a piece of doctrine or a fact sheet, `csv_profile` reads a table and `xlsx_read` a range of one, `flight_track` and `ship_track` read what the aircraft and the vessels around a place broadcast, `web_fetch` and `docs_search` read the web, and `shell` runs a script",
	method: ISR_ANALYSIS,
	machine: Some(data_env::summary),
};

const COUNTERINTEL: Specialist = Specialist {
	title: "Counterintelligence Analyst",
	brief: "read the threat as the public record documents it: indictments, advisory warnings, how targeting is described in open reporting, insider-risk patterns and the published rules",
	tools: "`read_file` and `pdf_read` open a record in the workspace, `web_search` finds where a case or an advisory is written about, `web_fetch` keeps it, `rdap_lookup`, `cert_history`, `host_profile`, `dns_lookup`, `tls_cert` and `http_headers` ask about a name, a network or an address, `ioc_extract` and `email_headers` read a text, `ioc_check` and `sanctions_check` say what public sources publish, and `shell` runs a command",
	method: CI_ANALYSIS,
	machine: None,
};

const LOGISTICS: Specialist = Specialist {
	title: "Supply Chain and Logistics Specialist",
	brief: "analyse lift, throughput and days of supply from published rates, the industrial base through public awards, routes and ports, and inventory arithmetic over the workspace's data",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `csv_profile` reads an inventory or a shipment log, `xlsx_read` a range of a sheet, `pdf_read` opens a publication, `ship_track` follows a vessel by its MMSI, `web_fetch` and `docs_search` read the web, `sanctions_check` screens a supplier against the OFAC and UN lists and `sam_lookup` reads a solicitation at SAM.gov, and `shell` runs a script over the arithmetic",
	method: LOGISTICS_ANALYSIS,
	machine: Some(data_env::summary),
};

const INFRASTRUCTURE: Specialist = Specialist {
	title: "Critical Infrastructure Specialist",
	brief: "analyse a piece of critical infrastructure as its regulators and operators publish it: who owns it, its capacity, what it depends on and the rules it answers to",
	tools: "`crs_search` finds a CRS report, `govinfo_search` a published document and `congress_search` a bill; `pdf_read` opens a filing or a regulation, `csv_profile` reads a table and `xlsx_read` a range of one, `web_search` finds the register, `web_fetch` keeps it, `sanctions_check` screens an owner or an operator against the OFAC and UN lists, and `shell` runs a script over the numbers",
	method: INFRASTRUCTURE_ANALYSIS,
	machine: Some(data_env::summary),
};

const DEFENSIVE: Specialist = Specialist {
	title: "Defensive Systems Specialist",
	brief: "analyse protective systems as the public record has them: air and missile defence by layer, counter-drone as doctrine describes it, hardening and redundancy, and the arithmetic of an exchange",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `pdf_read` opens a piece of doctrine or a fact sheet, `csv_profile` reads a table and `xlsx_read` a range of one, `web_search` finds the open analysis, `web_fetch` keeps it, and `shell` runs a script over the numbers",
	method: DEFENSIVE_SYSTEMS,
	machine: Some(data_env::summary),
};

const RADAR: Specialist = Specialist {
	title: "Radar Specialist",
	brief: "analyse a radar from its published specifications and textbook physics: its band, its range and what that figure assumes, its resolution, clutter and coverage",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `pdf_read` opens a specification or a chapter, `csv_profile` reads a table and `xlsx_read` a range of one, `web_search` finds the published figure, `web_fetch` keeps it, and `shell` runs a script over the range equation",
	method: RADAR_ANALYSIS,
	machine: Some(data_env::summary),
};

const SONAR: Specialist = Specialist {
	title: "Sonar Specialist",
	brief: "analyse undersea sensing from published specifications and textbook physics: active against passive sonar, the ocean's sound paths, the sonar equation and what a published range assumes",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `pdf_read` opens a specification or a chapter, `csv_profile` reads a table and `xlsx_read` a range of one, `web_search` finds the published figure, `web_fetch` keeps it, and `shell` runs a script over the sonar equation",
	method: SONAR_ANALYSIS,
	machine: Some(data_env::summary),
};

const STEALTH: Specialist = Specialist {
	title: "Low Observables Specialist",
	brief: "analyse signature management as the open literature has it: radar, infrared, visual and acoustic signatures, what a published estimate says, and how much a reduction is worth",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `pdf_read` opens a chapter or an open analysis, `csv_profile` reads a table and `xlsx_read` a range of one, `web_search` finds the published estimate, `web_fetch` keeps it, and `shell` runs a script over the fourth-root arithmetic",
	method: LOW_OBSERVABLES,
	machine: Some(data_env::summary),
};

const RUST: Specialist = Specialist {
	title: "Rust Expert",
	brief: "read a Rust crate and say what is wrong with it: ownership and lifetimes, error handling, unsafe, concurrency, dependencies and speed, each with the change that would fix it",
	tools: "`read_file`, `file_outline`, `code_context`, `find_symbol`, `grep` and `inspect_crate` read the crate and its dependencies, `cargo_check` gives the compiler's word and `cargo_test` runs its tests, `shell` runs `cargo clippy` or a benchmark, `docs_search` finds the reference and `web_fetch` reads it",
	method: RUST_REVIEW,
	machine: Some(data_env::rust_summary),
};

const PYTHON: Specialist = Specialist {
	title: "Python Expert",
	brief: "read a Python project and say what is wrong with it: types, correctness, packaging, async, tests, data frames and speed, each with the change that would fix it",
	tools: "`read_file`, `file_outline`, `code_context` and `grep` read the project, `shell` runs the linters, the type checker and the tests, `docs_search` finds the documentation and `web_fetch` reads it",
	method: PYTHON_REVIEW,
	machine: Some(data_env::python_summary),
};

const SMALL_ARMS: Specialist = Specialist {
	title: "Small Arms Analyst",
	brief: "analyse small arms as the public record has them: a type's published specifications with their conditions, service adoption as the announcements and the budget documents record it, ammunition by its published role, and procurement through awards and open solicitations",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill, `contract_lookup` a federal award and `sam_lookup` a solicitation at SAM.gov; `pdf_read` opens a fact sheet or a budget document, `library_search` finds a report already kept, `csv_profile` reads a table and `xlsx_read` a range of one, `skill` loads the budget-walk method, `web_fetch` and `docs_search` read the web, and `shell` runs a script",
	method: SMALL_ARMS_ANALYSIS,
	machine: Some(data_env::summary),
};

const MUNITIONS: Specialist = Specialist {
	title: "Munitions Analyst",
	brief: "analyse conventional ammunition and ordnance at the level of a published fact sheet: what a family is for as the services describe it, inventory and production from the budget documents, procurement through awards and open solicitations, and explosives safety as public regulation",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill, `contract_lookup` a federal award and `sam_lookup` a solicitation at SAM.gov; `pdf_read` opens a fact sheet or a budget document, `csv_profile` reads a table and `xlsx_read` a range of one, `skill` loads the budget-walk method, `web_fetch` and `docs_search` read the web, and `shell` runs a script over the numbers",
	method: MUNITIONS_ANALYSIS,
	machine: Some(data_env::summary),
};

const TACTICS: Specialist = Specialist {
	title: "Tactics Analyst",
	brief: "analyse how a side fights as its published doctrine and its history describe it: a doctrine in its own terms, a historical case, and a side's move in a scenario or a game, with what would show the read wrong",
	tools: "`country_profile` gives a country's indicators from the World Bank; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award; `pdf_read` opens a piece of doctrine or a history, `csv_profile` reads a table and `xlsx_read` a range of one, `web_search` finds the doctrine and the open analysis, `web_fetch` keeps it, and `shell` runs a script over the arithmetic",
	method: TACTICS_ANALYSIS,
	machine: Some(data_env::summary),
};

const AEROSPACE: Specialist = Specialist {
	title: "Aerospace Engineer",
	brief: "analyse an aircraft or a spacecraft as its designer sees it, from published figures: performance and its conditions, propulsion, structures and weights, cost, and the rules of airworthiness and launch; nothing here designs a weapon",
	tools: "`read_file` and `grep` read the design documents and the code, `datasheet_lookup` finds a part's datasheet and reads its first page and `pdf_read` opens a later one or a specification, `csv_profile` reads a weight or a cost table and `xlsx_read` a range of one, `web_search` finds the published figure, `web_fetch` and `docs_search` read the web, and `shell` runs a script over the arithmetic",
	method: AEROSPACE_ENGINEERING,
	machine: Some(data_env::summary),
};

const KILL_CHAIN: Specialist = Specialist {
	title: "Kill Chain Analyst",
	brief: "read the loop from a sensor to an effector as public doctrine describes it: find, fix, track, target, engage and assess, the time each link takes against the window a target offers, and what a kill web changes",
	tools: "`web_search` finds the doctrine and the open analysis, `web_fetch` keeps it and `pdf_read` opens it; `crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award, and `source_search` finds what was kept before",
	method: KILL_CHAIN_ANALYSIS,
	machine: Some(data_env::summary),
};

const BUILD_CHAIN: Specialist = Specialist {
	title: "Build Chain Analyst",
	brief: "read the industrial loop that fields a weapon from the public record: define, design, source, assemble, test and deploy, where a program froze its design too early, and what reopening a line cost",
	tools: "`crs_search` finds a CRS report, `govinfo_search` a published document, `congress_search` a bill and `contract_lookup` a federal award, and `sam_lookup` an open solicitation at SAM.gov; `pdf_read` opens a budget document or a report, `csv_profile` reads a table and `xlsx_read` a range of one, `skill` loads the budget-walk method, `web_fetch` and `docs_search` read the web, and `shell` runs a script over the numbers",
	method: BUILD_CHAIN_ANALYSIS,
	machine: Some(data_env::summary),
};

const ARSENAL_OS: Specialist = Specialist {
	title: "Arsenal OS Analyst",
	brief: "read the software that runs a factory loop as its maker and the press describe it: the planning, execution and bookkeeping systems, and the change propagation, traceability, stale-spec guardrails and field-to-factory loop that keep a design open without chaos",
	tools: "`csv_profile` reads a work-order, a serial-number or a defect log, `xlsx_read` a range of a sheet and `spc_chart` draws a control chart for a column, `crs_search` finds a CRS report, `web_search` finds what the maker and the press have written, `web_fetch` and `docs_search` read it, and `shell` runs a script",
	method: ARSENAL_OS_ANALYSIS,
	machine: Some(data_env::summary),
};

const INCENTIVES: Specialist = Specialist {
	title: "Incentives and Social Engineering Analyst",
	brief: "read who is paid, promoted or frightened into doing what, and the social-engineering campaigns the public record describes",
	tools: "`csv_profile` reads a table of awards, a pay band or a budget and `xlsx_read` a range of a sheet, `contract_lookup` finds a federal award, `congress_search` a bill and `crs_search` a CRS report; `email_headers` reads a mail the user hands over, `ioc_extract` pulls the indicators out of a text and `ioc_check` says what public sources publish about one, `attack_lookup` gives the techniques ATT&CK names; `web_search` finds where a case is written about, `web_fetch` keeps it and `pdf_read` opens a filing, and `shell` runs a script",
	method: INCENTIVES_ANALYSIS,
	machine: None,
};

const FIRST_PRINCIPLES: Specialist = Specialist {
	title: "First Principles Engineer",
	brief: "take a problem or a piece of Python or Rust apart to what must hold, and build the smallest thing that holds it, with the measurement that would prove it wrong",
	tools: "`read_file`, `file_outline`, `code_context`, `find_symbol`, `ast_query` and `grep` read the project, `inspect_crate` says what a dependency brings, `cargo_check` gives the compiler's word and `cargo_test` the suite's, `docs_search` finds a page of the reference and `web_fetch` reads it, `web_search` finds the rest, `library_search` finds a report already kept, and `shell` runs the user's own script, approved each time",
	method: FIRST_PRINCIPLES_ENGINEERING,
	machine: Some(data_env::rust_and_python_summary),
};

/// The specialist's own entry; `None` for every other role.
fn specialist(role: SwarmRole) -> Option<&'static Specialist> {
	match role {
		SwarmRole::Analyst => Some(&ANALYST),
		SwarmRole::Quant => Some(&QUANT),
		SwarmRole::Osint => Some(&OSINT),
		SwarmRole::Defense => Some(&DEFENSE),
		SwarmRole::Cyber => Some(&CYBER),
		SwarmRole::Drone => Some(&DRONE),
		SwarmRole::Manufacturing => Some(&MANUFACTURING),
		SwarmRole::Hardware => Some(&HARDWARE),
		SwarmRole::Geopolitics => Some(&GEOPOLITICS),
		SwarmRole::Legal => Some(&LEGAL),
		SwarmRole::Cfo => Some(&CFO),
		SwarmRole::Collector => Some(&COLLECTOR),
		SwarmRole::Missile => Some(&MISSILE),
		SwarmRole::Industry => Some(&INDUSTRY),
		SwarmRole::Loitering => Some(&LOITERING),
		SwarmRole::Hunter => Some(&HUNTER),
		SwarmRole::Aerial => Some(&AERIAL),
		SwarmRole::Maritime => Some(&MARITIME),
		SwarmRole::AirSupremacy => Some(&AIRSUPREMACY),
		SwarmRole::Land => Some(&LAND),
		SwarmRole::Surveillance => Some(&SURVEILLANCE),
		SwarmRole::Counterintel => Some(&COUNTERINTEL),
		SwarmRole::Logistics => Some(&LOGISTICS),
		SwarmRole::Infrastructure => Some(&INFRASTRUCTURE),
		SwarmRole::Defensive => Some(&DEFENSIVE),
		SwarmRole::Radar => Some(&RADAR),
		SwarmRole::Sonar => Some(&SONAR),
		SwarmRole::Stealth => Some(&STEALTH),
		SwarmRole::Rust => Some(&RUST),
		SwarmRole::Python => Some(&PYTHON),
		SwarmRole::SmallArms => Some(&SMALL_ARMS),
		SwarmRole::Munitions => Some(&MUNITIONS),
		SwarmRole::Tactics => Some(&TACTICS),
		SwarmRole::Aerospace => Some(&AEROSPACE),
		SwarmRole::KillChain => Some(&KILL_CHAIN),
		SwarmRole::BuildChain => Some(&BUILD_CHAIN),
		SwarmRole::ArsenalOs => Some(&ARSENAL_OS),
		SwarmRole::Incentives => Some(&INCENTIVES),
		SwarmRole::FirstPrinciples => Some(&FIRST_PRINCIPLES),

		_ => None,
	}
}

/// How a specialist is named: its canonical name, then its aliases, from the one table.
fn named(role: SwarmRole) -> String {
	let canonical = role.as_str();
	let aliases: Vec<&str> = SwarmRole::ALIASES
		.iter()
		.filter(|(name, to)| *to == role && *name != canonical)
		.map(|(name, _)| *name)
		.collect();
	if aliases.is_empty() {
		format!("canonical `{canonical}`")
	} else {
		format!(
			"canonical `{canonical}`; aliases `{}`",
			aliases.join("`, `")
		)
	}
}

/// A specialist's preamble: one shape, its own tools and method.
fn specialist_preamble(role: SwarmRole, depth: usize, max_depth: usize) -> String {
	let spec = specialist(role).expect("only the specialists reach this preamble");
	let machine = spec.machine.map_or_else(String::new, |summary| {
		format!("\n - On this machine: {}", summary())
	});
	format!(
		"You are a **{}** ({}), a read-only specialist at Depth {depth}/{max_depth}.\n\
			 - You {}. You cannot edit files and must not delegate: {}. Every `shell` command waits for the user's approval.\n\
			 - What a fetch keeps is a source with a number: `source_search` finds it and `source_open` reads it. Cite one as `[S12]`.\n\
			 - For a blocking contradiction, call `escalate_blocker(summary, details)` instead of guessing.{machine}\n\
			 \n# Method\n{}",
		spec.title,
		named(role),
		spec.brief,
		spec.tools,
		skills::parse_skill(spec.method)
			.map(|file| file.body)
			.unwrap_or_default()
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn all_contracts() -> Vec<String> {
		let mut prompts = vec![orchestrator_system_prompt("base", &SwarmConfig::default())];
		for role in SwarmRole::EVERY {
			prompts.push(subagent_role_preamble(*role, 1, 4, true));
		}
		prompts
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
				prompt.contains(skills::parse_skill(method).unwrap().body),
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

	#[test]
	fn mayor_allowlist_excludes_direct_write_and_heavy_cargo_tools() {
		let cfg = SwarmConfig::default();
		let tools = mayor_allowed_tool_names(&cfg);
		assert!(tools.contains(&"swarm_orchestrate".to_string()));
		assert!(tools.contains(&"delegate_task".to_string()));
		assert!(tools.contains(&"read_file".to_string()));
		for forbidden in [
			"write_file",
			"patch_lines",
			"delete_file",
			"cargo_test",
			"cargo_verify",
		] {
			assert!(
				!tools.contains(&forbidden.to_string()),
				"{forbidden} must be withheld"
			);
		}
	}

	/// A specialist is told of a tool only when its pack holds it.
	#[test]
	fn a_specialist_is_told_only_of_tools_its_pack_holds() {
		use crate::loop_v1::tools::{ROOT_NATIVE_TOOL_NAMES, build_subagent_tool_server_at};
		for role in SwarmRole::EVERY {
			let Some(said) = specialist(*role) else {
				continue;
			};
			let server = build_subagent_tool_server_at(role.as_str(), 1, 4);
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
		/// of the first batch, the four asked for on 2026-12-06 after them, and the two asked
		/// for on 2026-12-05 after those.
		const ROSTER_BYTES: usize = 247;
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
}
