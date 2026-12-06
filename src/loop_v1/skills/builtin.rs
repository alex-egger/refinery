//! The skills compiled into the binary: their bodies, the index of them, lookup by name.

use crate::loop_v1::swarm::specialists::{for_each_specialist, skill_builtin_entries};

/// The skills compiled into the binary, as `(name, SKILL.md)`.
pub(crate) const DATA_ANALYSIS: &str = include_str!("../../../skills/data-analysis/SKILL.md");
pub(crate) const QUANT_RESEARCH: &str =
	include_str!("../../../skills/quant-research/SKILL.md");
pub(crate) const OSINT_METHOD: &str = include_str!("../../../skills/osint-method/SKILL.md");
pub(crate) const DEFENSE_ANALYSIS: &str =
	include_str!("../../../skills/defense-analysis/SKILL.md");
pub(crate) const CYBER_REVIEW: &str = include_str!("../../../skills/cyber-review/SKILL.md");
pub(crate) const DRONE_ANALYSIS: &str =
	include_str!("../../../skills/drone-analysis/SKILL.md");
pub(crate) const PRODUCTION_ANALYSIS: &str =
	include_str!("../../../skills/production-analysis/SKILL.md");
pub(crate) const HARDWARE_DESIGN: &str =
	include_str!("../../../skills/hardware-design/SKILL.md");
pub(crate) const GEOPOLITICAL_ANALYSIS: &str =
	include_str!("../../../skills/geopolitical-analysis/SKILL.md");
pub(crate) const LEGAL_ANALYSIS: &str =
	include_str!("../../../skills/legal-analysis/SKILL.md");
pub(crate) const CFO_STRATEGY: &str = include_str!("../../../skills/cfo-strategy/SKILL.md");
pub(crate) const COLLECTION: &str = include_str!("../../../skills/collection/SKILL.md");
pub(crate) const MISSILE_ANALYSIS: &str =
	include_str!("../../../skills/missile-analysis/SKILL.md");
pub(crate) const DEFENSE_INDUSTRY: &str =
	include_str!("../../../skills/defense-industry/SKILL.md");
pub(crate) const LOITERING_MUNITIONS: &str =
	include_str!("../../../skills/loitering-munitions/SKILL.md");
pub(crate) const HUNTER_SEEKER: &str = include_str!("../../../skills/hunter-seeker/SKILL.md");
pub(crate) const AERIAL_PLATFORMS: &str =
	include_str!("../../../skills/aerial-platforms/SKILL.md");
pub(crate) const MARITIME_ANALYSIS: &str =
	include_str!("../../../skills/maritime-analysis/SKILL.md");
pub(crate) const COUNTERAIR_ANALYSIS: &str =
	include_str!("../../../skills/counterair-analysis/SKILL.md");
pub(crate) const LAND_WARFARE_ANALYSIS: &str =
	include_str!("../../../skills/land-warfare-analysis/SKILL.md");
pub(crate) const ISR_ANALYSIS: &str = include_str!("../../../skills/isr-analysis/SKILL.md");
pub(crate) const CI_ANALYSIS: &str = include_str!("../../../skills/ci-analysis/SKILL.md");
pub(crate) const LOGISTICS_ANALYSIS: &str =
	include_str!("../../../skills/logistics-analysis/SKILL.md");
pub(crate) const INFRASTRUCTURE_ANALYSIS: &str =
	include_str!("../../../skills/infrastructure-analysis/SKILL.md");
pub(crate) const DEFENSIVE_SYSTEMS: &str =
	include_str!("../../../skills/defensive-systems/SKILL.md");
pub(crate) const RADAR_ANALYSIS: &str =
	include_str!("../../../skills/radar-analysis/SKILL.md");
pub(crate) const SONAR_ANALYSIS: &str =
	include_str!("../../../skills/sonar-analysis/SKILL.md");
pub(crate) const LOW_OBSERVABLES: &str =
	include_str!("../../../skills/low-observables/SKILL.md");
pub(crate) const RUST_REVIEW: &str = include_str!("../../../skills/rust-review/SKILL.md");
pub(crate) const PYTHON_REVIEW: &str = include_str!("../../../skills/python-review/SKILL.md");
pub(crate) const SMALL_ARMS_ANALYSIS: &str =
	include_str!("../../../skills/small-arms-analysis/SKILL.md");
pub(crate) const MUNITIONS_ANALYSIS: &str =
	include_str!("../../../skills/munitions-analysis/SKILL.md");
pub(crate) const TACTICS_ANALYSIS: &str =
	include_str!("../../../skills/tactics-analysis/SKILL.md");
pub(crate) const AEROSPACE_ENGINEERING: &str =
	include_str!("../../../skills/aerospace-engineering/SKILL.md");
pub(crate) const KILL_CHAIN_ANALYSIS: &str =
	include_str!("../../../skills/kill-chain-analysis/SKILL.md");
pub(crate) const BUILD_CHAIN_ANALYSIS: &str =
	include_str!("../../../skills/build-chain-analysis/SKILL.md");
pub(crate) const ARSENAL_OS_ANALYSIS: &str =
	include_str!("../../../skills/arsenal-os-analysis/SKILL.md");
pub(crate) const INCENTIVES_ANALYSIS: &str =
	include_str!("../../../skills/incentives-analysis/SKILL.md");
pub(crate) const FIRST_PRINCIPLES_ENGINEERING: &str =
	include_str!("../../../skills/first-principles-engineering/SKILL.md");
pub(crate) const HOST_INTEGRITY: &str =
	include_str!("../../../skills/host-integrity/SKILL.md");
/// No role carries this one. A specialist loads it when it meets a justification book.
pub(crate) const BUDGET_WALK: &str = include_str!("../../../skills/budget-walk/SKILL.md");
/// No role carries this one. A side of a wargame loads it when its scenario names it, and it is
/// how a move is argued: intent, argument, action, outcome claimed, and the assumption beneath.
pub(crate) const MATRIX_GAME: &str = include_str!("../../../skills/matrix-game/SKILL.md");
/// No role carries this one. The four leaves of `/redteam` are briefed with it, one stance
/// each: the adversary, the assumptions, the effects and the steelman.
pub(crate) const RED_TEAM: &str = include_str!("../../../skills/red-team/SKILL.md");
/// No role carries this one. The game's referee runs under it: how a move is ruled `ok`,
/// `part` or `fail`, with one reason a reader can check against the table.
pub(crate) const WHITE_CELL: &str = include_str!("../../../skills/white-cell/SKILL.md");
/// No role carries this one. A side of a cyber tabletop loads it when its scenario names it:
/// the technique, the telemetry it would leave, the control that meets it.
pub(crate) const CYBER_TABLETOP: &str =
	include_str!("../../../skills/cyber-tabletop/SKILL.md");

// The built-in methods' index, generated from the one specialist list: each specialist
// carries the skill that is its method, then the methods no role carries.
pub(crate) const BUILTINS: &[(&str, &str)] = for_each_specialist!(skill_builtin_entries,
{
	("budget-walk", BUDGET_WALK),
	("matrix-game", MATRIX_GAME),
	("white-cell", WHITE_CELL),
	("cyber-tabletop", CYBER_TABLETOP),
	("red-team", RED_TEAM),
});

/// A built-in skill's `SKILL.md`, by name.
pub(crate) fn builtin(name: &str) -> Option<&'static str> {
	BUILTINS
		.iter()
		.find(|(known, _)| *known == name)
		.map(|(_, text)| *text)
}
