//! Deterministic Tool-Pack Compiler: role + depth requests become static native tool names.
//!
//! Compilation is pure: it reads only the supplied request and the existing
//! [`SwarmRole`] predicates. No config, ambient task context, or tool-server
//! state is consulted here, so equal requests always compile to equal packs.

use rig::tool::server::ToolServer;
#[cfg(test)]
use rig::tool::server::ToolServerHandle;

use super::{
	ach, advisory, ast_query, attack, cargo, checkpoint, code_context, country, data,
	datasheet, delegate, diff, feeds, find_symbol, fs_read, fs_write, grep, image_read,
	inspect_crate, ioc, library, mail, osint, osint_lookup, outline, pdf, public_record,
	refactor, rss, sam, sanctions, search, shell, spc, watch, wayback, web,
};
use crate::loop_v1::swarm::{EscalateBlocker, SwarmRole, orchestrate::SwarmOrchestrate};

/// Inputs that fully determine a compiled pack (no ambient state).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolPackRequest {
	pub role: String,
	pub depth: usize,
	pub max_depth: usize,
	/// Whether this caller may expose delegation tools; defaults to `true` for legacy callers.
	pub may_delegate: bool,
}

impl ToolPackRequest {
	pub(crate) fn new(role: &str, depth: usize, max_depth: usize) -> Self {
		Self {
			role: role.to_string(),
			depth,
			max_depth,
			may_delegate: true,
		}
	}

	/// Compile with an explicit delegation capability (e.g. a frozen launch envelope).
	pub(crate) fn with_may_delegate(mut self, may_delegate: bool) -> Self {
		self.may_delegate = may_delegate;
		self
	}
}

/// The mutually exclusive sandboxes used by child subagents: three by tier, and one for each
/// specialist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolPackKind {
	Lead,
	Polecat,
	Research,
	Analyst,
	Osint,
	Quant,
	Defense,
	Cyber,
	Drone,
	Manufacturing,
	Hardware,
	Geopolitics,
	Legal,
	Cfo,
	Collector,
	Missile,
	Industry,
	Loitering,
	Hunter,
	Aerial,
	Maritime,
	AirSupremacy,
	Land,
	Surveillance,
	Counterintel,
	Logistics,
	Infrastructure,
	Defensive,
	Radar,
	Sonar,
	Stealth,
	Rust,
	Python,
	SmallArms,
	Munitions,
	Tactics,
	Aerospace,
	KillChain,
	BuildChain,
	ArsenalOs,
	Incentives,
	FirstPrinciples,
}

/// A compiled, ordered list of native tool names with no server state attached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CompiledToolPack {
	pub kind: ToolPackKind,
	pub names: &'static [&'static str],
}

// Orders mirror the pre-compiler registries exactly (lead.rs and tools.rs).
const LEAD_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
	"find_symbol",
	"delegate_task",
	"swarm_orchestrate",
	"escalate_blocker",
	"web_fetch",
	"docs_search",
	"pdf_read",
];
const POLECAT_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
	"inspect_crate",
	"find_symbol",
	"ast_query",
	"write_file",
	"patch_lines",
	"move_file",
	"delete_file",
	"refactor_rename",
	"cargo_verify",
	"workspace_diff",
	"web_fetch",
	"docs_search",
	"pdf_read",
	"pdf_write",
	"escalate_blocker",
];
const RESEARCH_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
	"find_symbol",
	"inspect_crate",
	"web_fetch",
	"docs_search",
	"pdf_read",
	"escalate_blocker",
];
// The specialists are read-only leaves that run a script or look a host up, so each carries
// `shell`: a subagent's command waits for the user's approval in the same way the root's does.
const ANALYST_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"csv_profile",
	"web_fetch",
	"source_search",
	"source_open",
	"xlsx_read",
	"shell",
	"escalate_blocker",
];
const QUANT_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"csv_profile",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"xlsx_read",
	"spc_chart",
	"shell",
	"escalate_blocker",
];
const OSINT_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"web_search",
	"web_fetch",
	"docs_search",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"rdap_lookup",
	"cert_history",
	"host_profile",
	"ioc_extract",
	"ioc_check",
	"email_headers",
	"sanctions_check",
	"pdf_read",
	"source_search",
	"source_open",
	"flight_track",
	"ship_track",
	"shell",
	"escalate_blocker",
];
// Defense analysis reads what is published. A budget book, a piece of doctrine and a report are
// documents first, so the pack carries `pdf_read`; a table of programs is profiled like any CSV.
const DEFENSE_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"web_fetch",
	"docs_search",
	"pdf_read",
	"source_search",
	"source_open",
	"library_search",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"sam_lookup",
	"skill",
	"shell",
	"escalate_blocker",
];
/// Drone warfare analysis works from the same documents and the same tables, reads what
/// is in the air over a place, and looks at a picture of the system it reads about.
const DRONE_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"web_fetch",
	"docs_search",
	"pdf_read",
	"source_search",
	"source_open",
	"library_search",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"sam_lookup",
	"flight_track",
	"image_read",
	"skill",
	"shell",
	"escalate_blocker",
];
/// A cyber review adds the code under review, the lookups that show what a host exposes, and
/// what the public sources say of an indicator.
const CYBER_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"csv_profile",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"host_profile",
	"ioc_check",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"attack_lookup",
	"advisory_lookup",
	"shell",
	"escalate_blocker",
];
/// A line's production data gets what prices get.
const MANUFACTURING_TOOLS: &[&str] = QUANT_TOOLS;
/// Hardware and product design reads datasheets and a bill of materials, the code beside the
/// hardware, the web for a part and its price, and a picture of the board it reads about.
const HARDWARE_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"csv_profile",
	"pdf_read",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"datasheet_lookup",
	"image_read",
	"shell",
	"escalate_blocker",
];
/// Geopolitical analysis reads what defense reads, screens a name against the sanctions lists,
/// reads bills, published documents and CRS reports, argues its assessments in an ACH matrix,
/// and keeps who it read about in the dossier.
const GEOPOLITICS_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"web_fetch",
	"docs_search",
	"pdf_read",
	"sanctions_check",
	"source_search",
	"source_open",
	"dossier_add",
	"dossier_link",
	"dossier_query",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"ach",
	"shell",
	"escalate_blocker",
];
/// A legal read is a contract, a statute and the cases about it, with the correspondence beside,
/// a name screened against the sanctions lists and against SAM.gov's exclusions, and bills,
/// published documents and CRS reports.
const LEGAL_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"csv_profile",
	"pdf_read",
	"web_fetch",
	"docs_search",
	"sanctions_check",
	"source_search",
	"source_open",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"case_lookup",
	"sam_lookup",
	"shell",
	"escalate_blocker",
];
/// The books: a ledger, a workbook, a statement, a filing at the SEC, and a script over the
/// numbers.
const CFO_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"csv_profile",
	"xlsx_read",
	"pdf_read",
	"edgar_filing",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"shell",
	"escalate_blocker",
];

/// A collector searches, reads and keeps. Nothing here writes to the workspace.
const COLLECTOR_TOOLS: &[&str] = &[
	"read_directory",
	"web_search",
	"web_fetch",
	"wayback_fetch",
	"wayback_lookup",
	"feed_read",
	"source_search",
	"source_open",
	"library_search",
	"pdf_read",
	"csv_profile",
	"xlsx_read",
	"shell",
	"escalate_blocker",
];

/// Defense analysis with a spreadsheet beside it, a budget table, an inventory, a readiness
/// sheet, a table of organization, and the public record of awards, bills and reports.
const DEFENSE_SHEET_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"xlsx_read",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"pdf_read",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"skill",
	"shell",
	"escalate_blocker",
];
/// The same, with the web searched.
const DEFENSE_SEARCH_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"xlsx_read",
	"web_search",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"pdf_read",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"shell",
	"escalate_blocker",
];
/// A counterintelligence read is an OSINT read, plus the dossier: profiling is where its
/// entities are named, and every one of them is held to its stored source. Its assessment is
/// argued in an ACH matrix. The method names no one a suspect on open evidence, so the matrix
/// weighs hypotheses, never people.
const COUNTERINTEL_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"web_search",
	"web_fetch",
	"docs_search",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"rdap_lookup",
	"cert_history",
	"host_profile",
	"ioc_extract",
	"ioc_check",
	"email_headers",
	"sanctions_check",
	"pdf_read",
	"source_search",
	"source_open",
	"dossier_add",
	"dossier_link",
	"dossier_query",
	"flight_track",
	"ship_track",
	"ach",
	"shell",
	"escalate_blocker",
];
/// An aircraft is read like a part: its fact sheet, its budget line, a table of hours and costs.
const AERIAL_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"csv_profile",
	"xlsx_read",
	"pdf_read",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"shell",
	"escalate_blocker",
];
/// A naval platform class, a fleet and a shipbuilding budget: documents, tables and a script,
/// and the vessels in a box of sea as they broadcast themselves.
const MARITIME_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"xlsx_read",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"pdf_read",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"ship_track",
	"skill",
	"shell",
	"escalate_blocker",
];
/// The counter-air problem works from the same documents and the same arithmetic, and the
/// aircraft over a place as they broadcast themselves.
const AIR_SUPREMACY_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"xlsx_read",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"pdf_read",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"flight_track",
	"skill",
	"shell",
	"escalate_blocker",
];
/// A formation, its doctrine and its supply: the same.
const LAND_TOOLS: &[&str] = DEFENSE_SHEET_TOOLS;
/// A collection plan is built from doctrine, fact sheets and a table, and reads what is in
/// the air and on the water now.
const SURVEILLANCE_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"xlsx_read",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"pdf_read",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"flight_track",
	"ship_track",
	"skill",
	"shell",
	"escalate_blocker",
];
/// Lift and throughput: published rates, an inventory in the workspace, a script, a supplier
/// screened against the sanctions lists, a shipment's vessel followed by its MMSI, and a
/// solicitation read at SAM.gov.
const LOGISTICS_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"xlsx_read",
	"web_fetch",
	"docs_search",
	"sanctions_check",
	"source_search",
	"source_open",
	"pdf_read",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"ship_track",
	"sam_lookup",
	"shell",
	"escalate_blocker",
];
/// A program of record: the budget line, the fact sheet, and the buys by year.
const MISSILE_TOOLS: &[&str] = DEFENSE_SHEET_TOOLS;
/// A company: its filings, its backlog, the public record of its awards, its registration and
/// its exclusions at SAM.gov, its country's indicators, and its name and its suppliers'
/// screened against the sanctions lists.
const INDUSTRY_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"xlsx_read",
	"web_fetch",
	"docs_search",
	"sanctions_check",
	"source_search",
	"source_open",
	"pdf_read",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"edgar_filing",
	"sam_lookup",
	"shell",
	"escalate_blocker",
];
/// A loitering munition: the published analysis, found and then read, and a picture of the
/// munition asked about. Written out where it was an alias of the defense-search pack, so the
/// picture tool is its own.
const LOITERING_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"xlsx_read",
	"web_search",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"pdf_read",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"image_read",
	"shell",
	"escalate_blocker",
];
/// The other side's decisive point: the scenario, the published history, a table, and the ACH
/// matrix its indicators are argued in.
const HUNTER_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"xlsx_read",
	"web_search",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"pdf_read",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"ach",
	"shell",
	"escalate_blocker",
];
/// An asset of critical infrastructure: a filing, a register, a table, an owner screened
/// against the sanctions lists, and a bill or a regulation by keyword.
const INFRASTRUCTURE_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"xlsx_read",
	"web_search",
	"web_fetch",
	"docs_search",
	"sanctions_check",
	"source_search",
	"source_open",
	"pdf_read",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"shell",
	"escalate_blocker",
];
/// A protective system: doctrine, a fact sheet, the open analysis, and a table.
const DEFENSIVE_TOOLS: &[&str] = DEFENSE_SEARCH_TOOLS;
/// A radar, a sonar and a signature: published figures, a textbook chapter, and a script.
const RADAR_TOOLS: &[&str] = DEFENSE_SEARCH_TOOLS;
const SONAR_TOOLS: &[&str] = DEFENSE_SEARCH_TOOLS;
const STEALTH_TOOLS: &[&str] = DEFENSE_SEARCH_TOOLS;
/// A Rust crate read and checked: the code tools, the compiler and the tests, a command,
/// and the reference.
const RUST_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
	"find_symbol",
	"ast_query",
	"inspect_crate",
	"cargo_check",
	"cargo_test",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"shell",
	"escalate_blocker",
];
/// A Python project read and checked: the files, a command for the linters and the tests,
/// and the documentation.
const PYTHON_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"shell",
	"escalate_blocker",
];
/// Small arms as the public record has them: a fact sheet, a budget line, the awards and the
/// open solicitations, a table, and the budget-walk method.
const SMALL_ARMS_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"xlsx_read",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"pdf_read",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"skill",
	"sam_lookup",
	"library_search",
	"shell",
	"escalate_blocker",
];
/// Conventional ammunition at the depth of a published fact sheet: the same documents, tables
/// and open solicitations.
const MUNITIONS_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"xlsx_read",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"pdf_read",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"skill",
	"sam_lookup",
	"shell",
	"escalate_blocker",
];
/// Doctrine, a historical case and a side's move: the published doctrine, found and then read.
const TACTICS_TOOLS: &[&str] = DEFENSE_SEARCH_TOOLS;
/// An aircraft or a spacecraft as its designer sees it: a specification, a datasheet, a weight
/// or a cost table, and the published figure found on the web.
const AEROSPACE_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"csv_profile",
	"xlsx_read",
	"pdf_read",
	"web_search",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"datasheet_lookup",
	"shell",
	"escalate_blocker",
];
/// The loop from a sensor to an effector: the published doctrine and the open analysis, found
/// and then read.
const KILL_CHAIN_TOOLS: &[&str] = DEFENSE_SEARCH_TOOLS;
/// The industrial loop behind it: the budget documents, the awards, the open solicitations, a
/// table, and the budget-walk method.
const BUILD_CHAIN_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"csv_profile",
	"xlsx_read",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"pdf_read",
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
	"country_profile",
	"skill",
	"sam_lookup",
	"shell",
	"escalate_blocker",
];
/// The software that runs a factory loop: the line's data, a script, and what is published of
/// the systems.
const ARSENAL_OS_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"csv_profile",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"xlsx_read",
	"spc_chart",
	"pdf_read",
	"web_search",
	"crs_search",
	"shell",
	"escalate_blocker",
];
/// Who is paid into doing what, and a campaign as the record describes it: the filings, the
/// awards and a table of one's own, a mail's headers and its indicators, and the ATT&CK
/// techniques the pattern names.
const INCENTIVES_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"csv_profile",
	"xlsx_read",
	"pdf_read",
	"email_headers",
	"attack_lookup",
	"ioc_extract",
	"ioc_check",
	"web_search",
	"web_fetch",
	"docs_search",
	"wayback_fetch",
	"source_search",
	"source_open",
	"library_search",
	"contract_lookup",
	"congress_search",
	"crs_search",
	"shell",
	"escalate_blocker",
];
/// A problem taken apart to what must hold: the code-reading tools, the compiler and the
/// suite, a script behind the user's approval, and the documentation.
const FIRST_PRINCIPLES_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
	"find_symbol",
	"ast_query",
	"inspect_crate",
	"cargo_check",
	"cargo_test",
	"web_fetch",
	"docs_search",
	"web_search",
	"source_search",
	"source_open",
	"library_search",
	"shell",
	"escalate_blocker",
];

/// Compile a request into a deterministic pack.
///
/// `SwarmRole::parse` keeps every canonical name and alias on the same path;
/// the depth ceiling demotes orchestration roles to the research sandbox while
/// mutation-capable workers keep their write tools, and each specialist gets
/// the pack built for it.
pub(crate) fn compile(request: &ToolPackRequest) -> CompiledToolPack {
	let role = SwarmRole::parse(&request.role);
	let (kind, names) = if request.may_delegate
		&& role.can_orchestrate(request.depth, request.max_depth)
	{
		(ToolPackKind::Lead, LEAD_TOOLS)
	} else if role.mutates_workspace() {
		(ToolPackKind::Polecat, POLECAT_TOOLS)
	} else {
		match role {
			SwarmRole::Analyst => (ToolPackKind::Analyst, ANALYST_TOOLS),
			SwarmRole::Osint => (ToolPackKind::Osint, OSINT_TOOLS),
			SwarmRole::Quant => (ToolPackKind::Quant, QUANT_TOOLS),
			SwarmRole::Defense => (ToolPackKind::Defense, DEFENSE_TOOLS),
			SwarmRole::Cyber => (ToolPackKind::Cyber, CYBER_TOOLS),
			SwarmRole::Drone => (ToolPackKind::Drone, DRONE_TOOLS),
			SwarmRole::Manufacturing => (ToolPackKind::Manufacturing, MANUFACTURING_TOOLS),
			SwarmRole::Hardware => (ToolPackKind::Hardware, HARDWARE_TOOLS),
			SwarmRole::Geopolitics => (ToolPackKind::Geopolitics, GEOPOLITICS_TOOLS),
			SwarmRole::Legal => (ToolPackKind::Legal, LEGAL_TOOLS),
			SwarmRole::Cfo => (ToolPackKind::Cfo, CFO_TOOLS),
			SwarmRole::Collector => (ToolPackKind::Collector, COLLECTOR_TOOLS),
			SwarmRole::Missile => (ToolPackKind::Missile, MISSILE_TOOLS),
			SwarmRole::Industry => (ToolPackKind::Industry, INDUSTRY_TOOLS),
			SwarmRole::Loitering => (ToolPackKind::Loitering, LOITERING_TOOLS),
			SwarmRole::Hunter => (ToolPackKind::Hunter, HUNTER_TOOLS),
			SwarmRole::Aerial => (ToolPackKind::Aerial, AERIAL_TOOLS),
			SwarmRole::Maritime => (ToolPackKind::Maritime, MARITIME_TOOLS),
			SwarmRole::AirSupremacy => (ToolPackKind::AirSupremacy, AIR_SUPREMACY_TOOLS),
			SwarmRole::Land => (ToolPackKind::Land, LAND_TOOLS),
			SwarmRole::Surveillance => (ToolPackKind::Surveillance, SURVEILLANCE_TOOLS),
			SwarmRole::Counterintel => (ToolPackKind::Counterintel, COUNTERINTEL_TOOLS),
			SwarmRole::Logistics => (ToolPackKind::Logistics, LOGISTICS_TOOLS),
			SwarmRole::Infrastructure => (ToolPackKind::Infrastructure, INFRASTRUCTURE_TOOLS),
			SwarmRole::Defensive => (ToolPackKind::Defensive, DEFENSIVE_TOOLS),
			SwarmRole::Radar => (ToolPackKind::Radar, RADAR_TOOLS),
			SwarmRole::Sonar => (ToolPackKind::Sonar, SONAR_TOOLS),
			SwarmRole::Stealth => (ToolPackKind::Stealth, STEALTH_TOOLS),
			SwarmRole::Rust => (ToolPackKind::Rust, RUST_TOOLS),
			SwarmRole::Python => (ToolPackKind::Python, PYTHON_TOOLS),
			SwarmRole::SmallArms => (ToolPackKind::SmallArms, SMALL_ARMS_TOOLS),
			SwarmRole::Munitions => (ToolPackKind::Munitions, MUNITIONS_TOOLS),
			SwarmRole::Tactics => (ToolPackKind::Tactics, TACTICS_TOOLS),
			SwarmRole::Aerospace => (ToolPackKind::Aerospace, AEROSPACE_TOOLS),
			SwarmRole::KillChain => (ToolPackKind::KillChain, KILL_CHAIN_TOOLS),
			SwarmRole::BuildChain => (ToolPackKind::BuildChain, BUILD_CHAIN_TOOLS),
			SwarmRole::ArsenalOs => (ToolPackKind::ArsenalOs, ARSENAL_OS_TOOLS),
			SwarmRole::Incentives => (ToolPackKind::Incentives, INCENTIVES_TOOLS),
			SwarmRole::FirstPrinciples => {
				(ToolPackKind::FirstPrinciples, FIRST_PRINCIPLES_TOOLS)
			}
			_ => (ToolPackKind::Research, RESEARCH_TOOLS),
		}
	};
	CompiledToolPack { kind, names }
}

impl CompiledToolPack {
	/// Mount the compiled names, in order, onto a fresh recursion-free server. For the tests.
	#[cfg(test)]
	pub(crate) fn build_server(&self) -> ToolServerHandle {
		let mut server = ToolServer::new();
		for &name in self.names {
			server = mount_tool(server, name);
		}
		server.run()
	}
}

/// ToolServer accepts typed tools, not names: map each compiled static name
/// back to its native tool type without unsafe casts or borrowed registrations.
pub(crate) fn mount_tool(server: ToolServer, name: &str) -> ToolServer {
	match name {
		"read_directory" => server.tool(fs_read::ReadDirectory),
		"read_file" => server.tool(fs_read::ReadFile),
		"file_outline" => server.tool(outline::FileOutline),
		"code_context" => server.tool(code_context::CodeContext),
		"grep" => server.tool(grep::Grep),
		"inspect_crate" => server.tool(inspect_crate::InspectCrate),
		"find_symbol" => server.tool(find_symbol::FindSymbol),
		"ast_query" => server.tool(ast_query::AstQuery),
		"create_directory" => server.tool(fs_write::CreateDirectory),
		"write_file" => server.tool(fs_write::WriteFile),
		"append_file" => server.tool(fs_write::AppendFile),
		"patch_lines" => server.tool(fs_write::PatchLines),
		"move_file" => server.tool(fs_write::MoveFile),
		"delete_file" => server.tool(fs_write::DeleteFile),
		"refactor_rename" => server.tool(refactor::RefactorRename),
		"checkpoint_workspace" => server.tool(checkpoint::CheckpointWorkspace),
		"cargo_check" => server.tool(cargo::CargoCheck),
		"cargo_fmt" => server.tool(cargo::CargoFmt),
		"cargo_test" => server.tool(cargo::CargoTest),
		"cargo_verify" => server.tool(cargo::CargoVerify),
		"workspace_diff" => server.tool(diff::WorkspaceDiff),
		"delegate_task" => server.tool(delegate::DelegateTask),
		"swarm_orchestrate" => server.tool(SwarmOrchestrate),
		"escalate_blocker" => server.tool(EscalateBlocker),
		"web_fetch" => server.tool(web::WebFetch),
		"docs_search" => server.tool(web::DocsSearch),
		"csv_profile" => server.tool(data::CsvProfile),
		"dns_lookup" => server.tool(osint::DnsLookup),
		"tls_cert" => server.tool(osint::TlsCert),
		"http_headers" => server.tool(osint::HttpHeaders),
		"rdap_lookup" => server.tool(osint_lookup::RdapLookup),
		"cert_history" => server.tool(osint_lookup::CertHistory),
		"host_profile" => server.tool(osint_lookup::HostProfile),
		"ioc_extract" => server.tool(ioc::IocExtract),
		"ioc_check" => server.tool(ioc::IocCheck),
		"email_headers" => server.tool(mail::EmailHeaders),
		"sanctions_check" => server.tool(sanctions::SanctionsCheck),
		"contract_lookup" => server.tool(public_record::ContractLookup),
		"congress_search" => server.tool(public_record::CongressSearch),
		"govinfo_search" => server.tool(public_record::GovinfoSearch),
		"crs_search" => server.tool(public_record::CrsSearch),
		"attack_lookup" => server.tool(attack::AttackLookup),
		"advisory_lookup" => server.tool(advisory::AdvisoryLookup),
		"case_lookup" => server.tool(public_record::CaseLookup),
		"country_profile" => server.tool(country::CountryProfile),
		"datasheet_lookup" => server.tool(datasheet::DatasheetLookup),
		"edgar_filing" => server.tool(public_record::EdgarFiling),
		"spc_chart" => server.tool(spc::SpcChart),
		"flight_track" => server.tool(feeds::FlightTrack),
		"ship_track" => server.tool(feeds::ShipTrack),
		"sam_lookup" => server.tool(sam::SamLookup),
		"skill" => server.tool(crate::loop_v1::skills::SkillTool),
		"source_search" => server.tool(crate::loop_v1::memory::SourceSearch),
		"source_open" => server.tool(crate::loop_v1::memory::SourceOpen),
		"ach" => server.tool(ach::Ach),
		"dossier_add" => server.tool(crate::loop_v1::memory::DossierAdd),
		"dossier_link" => server.tool(crate::loop_v1::memory::DossierLink),
		"dossier_query" => server.tool(crate::loop_v1::memory::DossierQuery),
		"web_search" => server.tool(search::WebSearch),
		"wayback_fetch" => server.tool(wayback::WaybackFetch),
		"wayback_lookup" => server.tool(wayback::WaybackLookup),
		"feed_read" => server.tool(rss::FeedRead),
		"watch" => server.tool(watch::WatchTool),
		"library_search" => server.tool(library::LibrarySearch),
		"library_add" => server.tool(library::LibraryAdd),
		"xlsx_read" => server.tool(library::XlsxRead),
		"pdf_read" => server.tool(pdf::PdfRead),
		"image_read" => server.tool(image_read::ImageRead),
		"pdf_write" => server.tool(pdf::PdfWrite),
		"shell" => server.tool(shell::Shell),
		other => unreachable!("unmapped native tool name: {other}"),
	}
}

#[cfg(test)]
mod tests {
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

	fn pack(role: &str, depth: usize, max_depth: usize) -> CompiledToolPack {
		compile(&ToolPackRequest::new(role, depth, max_depth))
	}

	fn snapshot_names(pack: &CompiledToolPack) -> Vec<String> {
		pack.build_server()
			.snapshot()
			.names()
			.map(str::to_string)
			.collect()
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
		assert_eq!(
			snapshot_names(&compile(&first)),
			snapshot_names(&compile(&second))
		);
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
	fn compiled_names_match_server_snapshot_for_each_kind() {
		for role in SwarmRole::EVERY {
			let compiled = pack(role.as_str(), 1, 4);
			assert_eq!(compiled_names(&compiled), snapshot_names(&compiled));
		}
		// The lead's order is pinned by a list of its tools: it was the first pack, and its prompt
		// names them in this order.
		use rig::tool::Tool;
		let lead = [
			fs_read::ReadDirectory::NAME,
			fs_read::ReadFile::NAME,
			outline::FileOutline::NAME,
			code_context::CodeContext::NAME,
			grep::Grep::NAME,
			find_symbol::FindSymbol::NAME,
			delegate::DelegateTask::NAME,
			SwarmOrchestrate::NAME,
			EscalateBlocker::NAME,
			web::WebFetch::NAME,
			web::DocsSearch::NAME,
			pdf::PdfRead::NAME,
		];
		assert_eq!(compiled_names(&pack("lead", 1, 4)), lead);
	}

	#[test]
	fn may_delegate_false_compiles_leads_to_the_research_pack() {
		for role in ["convoy_lead", "lead", "rig_lead", "architect", "planner"] {
			let compiled = compile(&ToolPackRequest::new(role, 1, 4).with_may_delegate(false));
			assert_eq!(compiled.kind, ToolPackKind::Research, "{role}");
			assert_eq!(compiled.names, pack("lead", 4, 4).names);

			let names = snapshot_names(&compiled);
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
}
