//! The hardware packs: product design's datasheets, and small arms, munitions and the build chain from the public record.

/// Hardware and product design reads datasheets and a bill of materials, the code beside the
/// hardware, the web for a part and its price, and a picture of the board it reads about.
pub(super) const HARDWARE_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"grep",
	"csv_profile",
	"pdf_read",
	WEB_SOURCES,
	"datasheet_lookup",
	"image_read",
	SHELL_ESCALATE,
];

/// Small arms as the public record has them: a fact sheet, a budget line, the awards and the
/// open solicitations, a table, and the budget-walk method. The same nineteen tools the defense
/// specialist reads, so it is that pack and not a second copy of it: a change to one is a change
/// to both, until the two roles genuinely need different tools.
pub(super) const SMALL_ARMS_TOOLS: &[&str] = super::defense::DEFENSE_TOOLS;

/// Conventional ammunition at the depth of a published fact sheet: the same documents, tables
/// and open solicitations.
pub(super) const MUNITIONS_TOOLS: &[&str] = pack![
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
	"sam_lookup",
	SHELL_ESCALATE,
];

/// The industrial loop behind it: the budget documents, the awards, the open solicitations, a
/// table, and the budget-walk method. The same eighteen tools, so it is the munitions pack and
/// not a second copy of it.
pub(super) const BUILD_CHAIN_TOOLS: &[&str] = MUNITIONS_TOOLS;
