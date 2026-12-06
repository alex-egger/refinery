//! The hardware packs: product design's datasheets, and small arms, munitions and the build chain from the public record.

/// Hardware and product design reads datasheets and a bill of materials, the code beside the
/// hardware, the web for a part and its price, and a picture of the board it reads about.
pub(super) const HARDWARE_TOOLS: &[&str] = &[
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

/// Small arms as the public record has them: a fact sheet, a budget line, the awards and the
/// open solicitations, a table, and the budget-walk method.
pub(super) const SMALL_ARMS_TOOLS: &[&str] = &[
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
pub(super) const MUNITIONS_TOOLS: &[&str] = &[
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

/// The industrial loop behind it: the budget documents, the awards, the open solicitations, a
/// table, and the budget-walk method.
pub(super) const BUILD_CHAIN_TOOLS: &[&str] = &[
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
