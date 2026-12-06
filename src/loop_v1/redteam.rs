//! `/redteam`: four briefed leaves, one stance each, and a synthesis that ranks their
//! critiques into one report at `redteam/<slug>.md`.
//!
//! One concern a file: the stances and the briefs they are handed under [`stance`], the
//! target, its name and its slug under [`target`], the report's rendering and the card the
//! job sink shows under [`report`], the runs and the seam the tests replace under [`job`],
//! and the tests beside them under [`tests`].

use crate::loop_v1::skills;

mod job;
mod report;
mod stance;
mod target;
#[cfg(test)]
mod tests;

pub(crate) use job::{RealLeaves, run_redteam};
pub(crate) use report::start_line;
pub(crate) use target::resolve_target;

/// The method's body, as a specialist's method is embedded: the frontmatter off, so a leaf's
/// instructions carry only what it argues with.
pub(crate) fn method_body() -> String {
	skills::parse_skill(skills::RED_TEAM)
		.map(|file| file.body.to_string())
		.unwrap_or_default()
}
