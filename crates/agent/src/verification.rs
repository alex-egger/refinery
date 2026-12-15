//! Harness verification gate for unverified build-file edits.

use std::collections::VecDeque;

use ratatui::text::Line;

use refinery_base::Result;
use refinery_catalog::workspace_pending_verification;
use refinery_tui::FrontEnd;
use refinery_tui::cards::{body, warn};

/// Queue one verification follow-up turn when build files changed without a green
/// check + test cycle. The gate is used at most once per user prompt.
pub(super) fn maybe_enqueue_verification_gate(
	tui: &mut dyn FrontEnd,
	queued_prompts: &mut VecDeque<String>,
	auto_verify_used: &mut bool,
) -> Result<()> {
	if queued_prompts.is_empty()
		&& !*auto_verify_used
		&& let Some((dirty_files, check_ok, test_ok)) = workspace_pending_verification()
	{
		*auto_verify_used = true;
		let gate_prompt = build_verification_gate_prompt(&dirty_files, check_ok, test_ok);
		tui.commit_system_note(
			"verification gate",
			vec![Line::from(vec![
				warn("⚠ unverified build edits ("),
				body(dirty_files.join(", ")),
				warn(") — auto-running verification pass"),
			])],
		)?;
		queued_prompts.push_back(gate_prompt);
	}

	Ok(())
}

fn build_verification_gate_prompt(
	dirty_files: &[String],
	check_passed: bool,
	test_passed: bool,
) -> String {
	let missing = match (check_passed, test_passed) {
		(false, false) => "`cargo_verify` (or `cargo_check` + `cargo_test`)",
		(true, false) => "`cargo_test` (compilation passed, but unit tests have not been run)",
		(false, true) => "`cargo_check` (full target compilation check has not passed)",
		(true, true) => "`cargo_verify`",
	};
	format!(
		"[harness verification gate]: Modified build files ({}) are still unverified. Run {missing} now, fix any compilation errors, warnings, or failing tests, and confirm everything is green.",
		dirty_files.join(", ")
	)
}

#[cfg(test)]
mod tests;
