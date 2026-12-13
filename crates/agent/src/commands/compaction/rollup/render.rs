//! Turning the facts into the `[Context Rollup]` message the transcript carries: the header, then
//! one section per kind of fact, each trimmed to what a compact rollup has room for.

use super::facts::RollupFacts;

/// The rollup text for `facts`. A compact rollup keeps only the first and last few of a long
/// list and says how many it left out; a full one keeps more of it.
pub(super) fn render_rollup(facts: &RollupFacts, compact_rollup: bool) -> String {
	let mut lines = Vec::new();
	lines.push(format!(
		"[Context Rollup — {} prior message(s) compacted to conserve tokens]",
		facts.total_count()
	));

	if !facts.user_requests.is_empty() {
		lines.push("• Compacted User Requests:".to_string());
		// How many fit whole, and how many of those come from each end when they do not.
		let (head, tail, shown) = if compact_rollup { (1, 3, 4) } else { (3, 5, 8) };
		if facts.user_requests.len() <= shown {
			for req in &facts.user_requests {
				lines.push(format!("  - {req}"));
			}
		} else {
			for req in facts.user_requests.iter().take(head) {
				lines.push(format!("  - {req}"));
			}
			lines.push(format!(
				"  - ... ({} intermediate requests)",
				facts.user_requests.len() - shown
			));
			for req in facts
				.user_requests
				.iter()
				.skip(facts.user_requests.len() - tail)
			{
				lines.push(format!("  - {req}"));
			}
		}
	}

	if !facts.files_modified.is_empty() {
		lines.push("• Workspace Files Modified:".to_string());
		if compact_rollup && facts.files_modified.len() > 8 {
			for file in facts.files_modified.iter().take(8) {
				lines.push(format!("  - {file}"));
			}
			lines.push(format!(
				"  - ... (+{} more files)",
				facts.files_modified.len() - 8
			));
		} else {
			for file in &facts.files_modified {
				lines.push(format!("  - {file}"));
			}
		}
	}

	if !facts.subtasks.is_empty() {
		lines.push("• Delegated Subtasks Completed:".to_string());
		if compact_rollup && facts.subtasks.len() > 3 {
			for sub in facts.subtasks.iter().take(3) {
				lines.push(format!("  - {sub}"));
			}
			lines.push(format!(
				"  - ... (+{} more subtasks)",
				facts.subtasks.len() - 3
			));
		} else {
			for sub in &facts.subtasks {
				lines.push(format!("  - {sub}"));
			}
		}
	}

	if facts.had_verification {
		lines.push("• Verification: Completed Cargo check/test suites.".to_string());
	}

	lines.join("\n")
}
