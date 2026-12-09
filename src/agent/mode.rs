//! The mode a tab answers in.
//!
//! `refinery build` and `refinery design` open the terminal UI in a mode, and `/build` and
//! `/design` set one by hand. A mode is one paragraph put in front of every prompt the tab
//! sends, which the screen never shows: the model is told what kind of answer this tab wants,
//! and the user goes on typing ordinary prompts. Nothing else changes — every tool still asks
//! before it runs, and a mode is not a permission.

/// What a tab answers under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
	/// Make the change in the workspace, then verify it.
	Build,
	/// Plan, and change nothing.
	Design,
}

/// What the model is told in a tab that builds.
const BUILD: &str = "[build mode] This tab builds. Make the change in the workspace, then verify it: read before you write, keep the change to what was asked, and finish by running the project's own checks — `cargo_verify` for a Rust workspace, or whatever the project documents — and by fixing what they report. Say what you changed, what you ran, and what is still unverified. Do not stop at a plan.";

/// What the model is told in a tab that designs.
const DESIGN: &str = "[design mode] This tab designs. Plan before anything changes: read and search as much as you need, then answer with the plan — the steps in order, the files each step touches, the risks, and how each step is checked. Do not edit a file, run a command that changes the workspace, or hand an edit to a subagent. Where a step needs a decision only the user can make, ask it and stop. Say plainly that nothing was changed.";

impl Mode {
	/// The mode's name, as `/build` and `/design` spell it.
	pub(super) fn name(self) -> &'static str {
		match self {
			Self::Build => "build",
			Self::Design => "design",
		}
	}

	/// What every prompt in the tab is answered under.
	pub(super) fn directive(self) -> &'static str {
		match self {
			Self::Build => BUILD,
			Self::Design => DESIGN,
		}
	}

	/// What goes in front of a prompt sent in `mode`, and nothing at all outside one.
	pub(super) fn preamble(mode: Option<Self>) -> String {
		mode.map(|mode| format!("{}\n\n", mode.directive()))
			.unwrap_or_default()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_mode_puts_its_directive_in_front_of_a_prompt_and_nothing_goes_without_one() {
		assert_eq!(Mode::preamble(None), "");
		assert!(Mode::preamble(Some(Mode::Build)).starts_with("[build mode]"));
		assert!(Mode::preamble(Some(Mode::Design)).starts_with("[design mode]"));
		// It is a paragraph of its own, so what follows it starts a new one.
		assert!(Mode::preamble(Some(Mode::Build)).ends_with("\n\n"));
	}

	#[test]
	fn each_mode_says_the_one_thing_that_makes_it_itself() {
		let build = Mode::Build.directive();
		assert!(build.contains("verify") && build.contains("Do not stop at a plan"));
		let design = Mode::Design.directive();
		assert!(
			design.contains("Do not edit a file") && design.contains("nothing was changed")
		);
		// Neither can be mistaken for the other.
		assert!(!build.contains("[design mode]") && !design.contains("[build mode]"));
		assert_eq!(Mode::Build.name(), "build");
		assert_eq!(Mode::Design.name(), "design");
	}
}
