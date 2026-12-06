//! Harness verification gate for unverified build-file edits.

use std::collections::VecDeque;

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::{
	Result,
	loop_v1::{
		catalog::workspace_pending_verification,
		tui::{
			InlineTui,
			theme::{ACCENT_WARN, TEXT_BODY},
		},
	},
};

/// Queue one verification follow-up turn when build files changed without a green
/// check + test cycle. The gate is used at most once per user prompt.
pub(super) fn maybe_enqueue_verification_gate(
	tui: &mut InlineTui,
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
				Span::styled(
					"⚠ unverified build edits (",
					Style::default().fg(ACCENT_WARN),
				),
				Span::styled(dirty_files.join(", "), Style::default().fg(TEXT_BODY)),
				Span::styled(
					") — auto-running verification pass",
					Style::default().fg(ACCENT_WARN),
				),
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
mod tests {
	use super::*;

	#[test]
	fn verification_gate_prompt_pinpoints_missing_stage() {
		let both = build_verification_gate_prompt(&["src/lib.rs".to_string()], false, false);
		assert!(both.contains("cargo_verify"));
		assert!(both.contains("src/lib.rs"));

		let test_only =
			build_verification_gate_prompt(&["src/main.rs".to_string()], true, false);
		assert!(test_only.contains("cargo_test"));
		assert!(!test_only.contains("cargo_check"));

		let check_only =
			build_verification_gate_prompt(&["Cargo.toml".to_string()], false, true);
		assert!(check_only.contains("cargo_check"));
		assert!(check_only.contains("Cargo.toml"));

		let green = build_verification_gate_prompt(&["build.rs".to_string()], true, true);
		assert!(green.contains("cargo_verify"));
	}
}
