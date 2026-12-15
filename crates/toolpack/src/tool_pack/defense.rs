//! The defense family's packs: the document, sheet and search bases, each alias beside the list it copies, and the roles built on them.

// Defense analysis reads what is published. A budget book, a piece of doctrine and a report are
// documents first, so the pack carries `pdf_read`; a table of programs is profiled like any CSV,
// and the method sends the analyst into the budget-walk method, which reads an exhibit as a sheet.
pub(super) const DEFENSE_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	TABLES,
	WEB,
	"pdf_read",
	SOURCES,
	"library_search",
	FEDERAL_AWARDS,
	"country_profile",
	"sam_lookup",
	"skill",
	SHELL_ESCALATE,
];

/// Defense analysis with a spreadsheet beside it, a budget table, an inventory, a readiness
/// sheet, a table of organization, and the public record of awards, bills and reports.
pub(super) const DEFENSE_SHEET_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	TABLES,
	WEB_SOURCES,
	"pdf_read",
	FEDERAL_AWARDS,
	"country_profile",
	"skill",
	SHELL_ESCALATE,
];

/// A formation, its doctrine and its supply: the same.
pub(super) const LAND_TOOLS: &[&str] = DEFENSE_SHEET_TOOLS;

/// A program of record: the budget line, the fact sheet, and the buys by year.
pub(super) const MISSILE_TOOLS: &[&str] = DEFENSE_SHEET_TOOLS;

/// The same, with the web searched.
pub(super) const DEFENSE_SEARCH_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	TABLES,
	"web_search",
	WEB_SOURCES,
	"pdf_read",
	FEDERAL_AWARDS,
	"country_profile",
	SHELL_ESCALATE,
];

/// A protective system: doctrine, a fact sheet, the open analysis, and a table.
pub(super) const DEFENSIVE_TOOLS: &[&str] = DEFENSE_SEARCH_TOOLS;
/// A radar, a sonar and a signature: published figures, a textbook chapter, and a script.
pub(super) const RADAR_TOOLS: &[&str] = DEFENSE_SEARCH_TOOLS;
pub(super) const SONAR_TOOLS: &[&str] = DEFENSE_SEARCH_TOOLS;
pub(super) const STEALTH_TOOLS: &[&str] = DEFENSE_SEARCH_TOOLS;

/// Doctrine, a historical case and a side's move: the published doctrine, found and then read.
pub(super) const TACTICS_TOOLS: &[&str] = DEFENSE_SEARCH_TOOLS;

/// The loop from a sensor to an effector: the published doctrine and the open analysis, found
/// and then read.
pub(super) const KILL_CHAIN_TOOLS: &[&str] = DEFENSE_SEARCH_TOOLS;

/// Drone warfare analysis works from the same documents and the same tables, reads what
/// is in the air over a place, and looks at a picture of the system it reads about.
pub(super) const DRONE_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"csv_profile",
	WEB,
	"pdf_read",
	SOURCES,
	"library_search",
	FEDERAL_AWARDS,
	"country_profile",
	"sam_lookup",
	"flight_track",
	"image_read",
	"skill",
	SHELL_ESCALATE,
];

/// A counterintelligence read is an OSINT read, plus the dossier: profiling is where its
/// entities are named, and every one of them is held to its stored source. Its assessment is
/// argued in an ACH matrix. The method names no one a suspect on open evidence, so the matrix
/// weighs hypotheses, never people.
pub(super) const COUNTERINTEL_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"web_search",
	WEB,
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
	SOURCES,
	"dossier_add",
	"dossier_link",
	"dossier_query",
	"flight_track",
	"ship_track",
	"ach",
	SHELL_ESCALATE,
];

/// An aircraft is read like a part: its fact sheet, its budget line, a table of hours and costs.
pub(super) const AERIAL_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"grep",
	TABLES,
	"pdf_read",
	WEB_SOURCES,
	FEDERAL_AWARDS,
	SHELL_ESCALATE,
];

/// A naval platform class, a fleet and a shipbuilding budget: documents, tables and a script,
/// and the vessels in a box of sea as they broadcast themselves.
pub(super) const MARITIME_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	TABLES,
	WEB_SOURCES,
	"pdf_read",
	FEDERAL_AWARDS,
	"country_profile",
	"ship_track",
	"skill",
	SHELL_ESCALATE,
];

/// The counter-air problem works from the same documents and the same arithmetic, and the
/// aircraft over a place as they broadcast themselves.
pub(super) const AIR_SUPREMACY_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	TABLES,
	WEB_SOURCES,
	"pdf_read",
	FEDERAL_AWARDS,
	"country_profile",
	"flight_track",
	"skill",
	SHELL_ESCALATE,
];

/// A collection plan is built from doctrine, fact sheets and a table, and reads what is in
/// the air and on the water now.
pub(super) const SURVEILLANCE_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	TABLES,
	WEB_SOURCES,
	"pdf_read",
	FEDERAL_AWARDS,
	"country_profile",
	"flight_track",
	"ship_track",
	"skill",
	SHELL_ESCALATE,
];

/// Lift and throughput: published rates, an inventory in the workspace, a script, a supplier
/// screened against the sanctions lists, a shipment's vessel followed by its MMSI, and a
/// solicitation read at SAM.gov.
pub(super) const LOGISTICS_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	TABLES,
	WEB,
	"sanctions_check",
	SOURCES,
	"pdf_read",
	FEDERAL_AWARDS,
	"country_profile",
	"ship_track",
	"sam_lookup",
	SHELL_ESCALATE,
];

/// A company: its filings, its backlog, the public record of its awards, its registration and
/// its exclusions at SAM.gov, its country's indicators, and its name and its suppliers'
/// screened against the sanctions lists.
pub(super) const INDUSTRY_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	TABLES,
	WEB,
	"sanctions_check",
	SOURCES,
	"pdf_read",
	FEDERAL_AWARDS,
	"country_profile",
	"edgar_filing",
	"sam_lookup",
	SHELL_ESCALATE,
];

/// A loitering munition: the published analysis, found and then read, and a picture of the
/// munition asked about. Written out where it was an alias of the defense-search pack, so the
/// picture tool is its own.
pub(super) const LOITERING_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	TABLES,
	"web_search",
	WEB_SOURCES,
	"pdf_read",
	FEDERAL_AWARDS,
	"country_profile",
	"image_read",
	SHELL_ESCALATE,
];

/// The other side's decisive point: the scenario, the published history, a table, and the ACH
/// matrix its indicators are argued in.
pub(super) const HUNTER_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	TABLES,
	"web_search",
	WEB_SOURCES,
	"pdf_read",
	FEDERAL_AWARDS,
	"country_profile",
	"ach",
	SHELL_ESCALATE,
];

/// An aircraft or a spacecraft as its designer sees it: a specification, a datasheet, a weight
/// or a cost table, and the published figure found on the web.
pub(super) const AEROSPACE_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"grep",
	TABLES,
	"pdf_read",
	"web_search",
	WEB_SOURCES,
	"datasheet_lookup",
	SHELL_ESCALATE,
];

/// The software that runs a factory loop: the line's data, a script, and what is published of
/// the systems.
pub(super) const ARSENAL_OS_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"grep",
	"csv_profile",
	WEB_SOURCES,
	"xlsx_read",
	"spc_chart",
	"pdf_read",
	"web_search",
	"crs_search",
	SHELL_ESCALATE,
];
