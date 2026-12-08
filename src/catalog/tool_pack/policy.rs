//! The policy and law packs: geopolitics, legal and critical infrastructure, each built on the federal public record.

/// Geopolitical analysis reads what defense reads, screens a name against the sanctions lists,
/// reads bills, published documents and CRS reports, argues its assessments in an ACH matrix,
/// and keeps who it read about in the dossier.
pub(super) const GEOPOLITICS_TOOLS: &[&str] = &[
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
pub(super) const LEGAL_TOOLS: &[&str] = &[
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

/// An asset of critical infrastructure: a filing, a register, a table, an owner screened
/// against the sanctions lists, and a bill or a regulation by keyword.
pub(super) const INFRASTRUCTURE_TOOLS: &[&str] = &[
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
