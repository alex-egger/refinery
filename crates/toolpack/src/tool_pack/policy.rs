//! The policy and law packs: geopolitics, legal and critical infrastructure, each built on the federal public record.

/// Geopolitical analysis reads what defense reads, screens a name against the sanctions lists,
/// reads bills, published documents and CRS reports, argues its assessments in an ACH matrix,
/// and keeps who it read about in the dossier.
pub(super) const GEOPOLITICS_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"csv_profile",
	WEB,
	"pdf_read",
	"sanctions_check",
	SOURCES,
	"dossier_add",
	"dossier_link",
	"dossier_query",
	FEDERAL,
	"country_profile",
	"ach",
	SHELL_ESCALATE,
];

/// A legal read is a contract, a statute and the cases about it, with the correspondence beside,
/// a name screened against the sanctions lists and against SAM.gov's exclusions, and bills,
/// published documents and CRS reports.
pub(super) const LEGAL_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"grep",
	"csv_profile",
	"pdf_read",
	WEB,
	"sanctions_check",
	SOURCES,
	FEDERAL,
	"case_lookup",
	"sam_lookup",
	SHELL_ESCALATE,
];

/// An asset of critical infrastructure: a filing, a register, a table, an owner screened
/// against the sanctions lists, and a bill or a regulation by keyword.
pub(super) const INFRASTRUCTURE_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	TABLES,
	"web_search",
	WEB,
	"sanctions_check",
	SOURCES,
	"pdf_read",
	FEDERAL,
	SHELL_ESCALATE,
];
