#![forbid(unsafe_code)]

//! Skills: folders of instructions the model loads when a task calls for one.
//!
//! A skill is a folder with a `SKILL.md`: two frontmatter lines, `name` and `description`, then
//! the method, plus optional scripts and references. Three sources, each taking a name over
//! from the one before: the skills compiled into the binary, `~/.config/refinery/skills/`, and
//! `<workspace>/.refinery/skills/`.

mod builtin;
mod discovery;
mod file;
mod loaded;
mod prompt;
mod skill;
mod tool;

pub use builtin::{
	AERIAL_PLATFORMS, AEROSPACE_ENGINEERING, ARSENAL_OS_ANALYSIS, BUILD_CHAIN_ANALYSIS,
	CFO_STRATEGY, CI_ANALYSIS, COLLECTION, COUNTERAIR_ANALYSIS, CYBER_REVIEW, DATA_ANALYSIS,
	DEFENSE_ANALYSIS, DEFENSE_INDUSTRY, DEFENSIVE_SYSTEMS, DRONE_ANALYSIS,
	FIRST_PRINCIPLES_ENGINEERING, GEOPOLITICAL_ANALYSIS, HARDWARE_DESIGN, HOST_INTEGRITY,
	HUNTER_SEEKER, INCENTIVES_ANALYSIS, INFRASTRUCTURE_ANALYSIS, ISR_ANALYSIS,
	KILL_CHAIN_ANALYSIS, LAND_WARFARE_ANALYSIS, LEGAL_ANALYSIS, LOGISTICS_ANALYSIS,
	LOITERING_MUNITIONS, LOW_OBSERVABLES, MARITIME_ANALYSIS, MISSILE_ANALYSIS,
	MUNITIONS_ANALYSIS, OSINT_METHOD, PRODUCTION_ANALYSIS, PYTHON_REVIEW, QUANT_RESEARCH,
	RADAR_ANALYSIS, RED_TEAM, RUST_REVIEW, SMALL_ARMS_ANALYSIS, SONAR_ANALYSIS,
	TACTICS_ANALYSIS, builtin,
};
pub use discovery::{discover, find, unknown_skill};
pub use file::parse_skill;
pub use loaded::{loaded_names, rebuild_requested, take_rebuild_request};
pub use prompt::{bodies, prompt_section};
pub use skill::slashes;
pub use tool::{SkillTool, native_tools_named};

pub(crate) const MAX_SKILLS: usize = 64;
const MAX_NAME_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 1_000;
/// A skill's instructions, whole. Past it the skill is refused: it would not fit a prompt.
const MAX_BODY_BYTES: u64 = 32 * 1024;
/// How much of a `SKILL.md` is read to learn its name and description.
const MAX_META_BYTES: u64 = 64 * 1024;
/// How much of a description the prompt's index carries.
pub const INDEX_DESCRIPTION_CHARS: usize = 120;
/// Files beside the method that one `load` lists.
const MAX_LISTED_FILES: usize = 40;
/// The file that makes a folder a skill.
const SKILL_FILE: &str = "SKILL.md";

/// What a test of what the model is told about the skills needs of the skills: here, and in
/// the crates above that hold such a test.
#[cfg(any(test, feature = "test-support"))]
pub use {
	builtin::BUILTINS,
	discovery::discover_in,
	file::Source,
	loaded::reset_for_tests,
	prompt::{bodies_in, prompt_section_in},
	rig::tool::ToolExecutionError,
	std::path::{Path, PathBuf},
	tool::{SkillArgs, check_exposure, exec_in},
};

#[cfg(test)]
mod tests;
