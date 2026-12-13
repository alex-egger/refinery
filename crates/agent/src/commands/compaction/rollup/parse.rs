//! Reading a rollup that is already in the transcript: what an earlier compaction left behind,
//! so the next one carries it forward instead of dropping it.

use std::collections::BTreeSet;

/// What one `[Context Rollup]` message in the transcript said.
#[derive(Default)]
pub(super) struct ParsedRollup {
	pub(super) prior_count: usize,
	pub(super) user_requests: Vec<String>,
	pub(super) files_modified: BTreeSet<String>,
	pub(super) subtasks: Vec<String>,
	pub(super) had_verification: bool,
}

/// Read one rollup message back. Requests and subtasks keep their first-seen order and lose
/// their duplicates; an elision line (`- ...`) is not one of them.
pub(super) fn parse_existing_rollup(raw: &str) -> ParsedRollup {
	let mut parsed = ParsedRollup::default();
	let mut current_section = "";

	for line in raw.lines() {
		let trimmed = line.trim();
		if trimmed.starts_with("[Context Rollup —") {
			if let Some(after_dash) = trimmed.split('—').nth(1)
				&& let Some(num_str) = after_dash.split_whitespace().next()
				&& let Ok(cnt) = num_str.parse::<usize>()
			{
				parsed.prior_count += cnt;
			}
			continue;
		}
		if trimmed.starts_with("• Compacted User Requests:") {
			current_section = "requests";
			continue;
		}
		if trimmed.starts_with("• Workspace Files Modified:") {
			current_section = "files";
			continue;
		}
		if trimmed.starts_with("• Delegated Subtasks Completed:") {
			current_section = "subtasks";
			continue;
		}
		if trimmed.starts_with("• Verification:") {
			parsed.had_verification = true;
			current_section = "";
			continue;
		}
		if trimmed.starts_with("• Earlier History Summary:") {
			continue;
		}
		if let Some(item) = trimmed.strip_prefix("- ") {
			if item.starts_with("...") {
				continue;
			}
			match current_section {
				"requests" => {
					if !parsed.user_requests.iter().any(|r| r == item) {
						parsed.user_requests.push(item.to_string());
					}
				}
				"files" => {
					parsed.files_modified.insert(item.to_string());
				}
				"subtasks" if !parsed.subtasks.iter().any(|s| s == item) => {
					parsed.subtasks.push(item.to_string());
				}
				_ => {}
			}
		}
	}

	parsed
}
