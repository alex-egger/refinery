//! Construction and parsing of `[Context Rollup]` summary messages.

use rig::message::{Message, UserContent};

use super::super::summary::preview_single_line;

#[derive(Default)]
struct ParsedRollup {
	prior_count: usize,
	user_requests: Vec<String>,
	files_modified: std::collections::BTreeSet<String>,
	subtasks: Vec<String>,
	had_verification: bool,
}

fn parse_existing_rollup(raw: &str) -> ParsedRollup {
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

pub(super) fn build_compaction_rollup(
	evicted: &[Message],
	compact_rollup: bool,
) -> Option<String> {
	if evicted.is_empty() {
		return None;
	}

	let mut user_requests = Vec::new();
	let mut files_modified = std::collections::BTreeSet::new();
	let mut had_verification = false;
	let mut subtasks = Vec::new();
	let mut accumulated_prior_count = 0usize;
	let mut non_rollup_evicted_count = 0usize;

	for msg in evicted {
		match msg {
			Message::User { content } => {
				let mut is_rollup = false;
				for item in content {
					if let UserContent::Text(t) = item {
						let text = t.text.trim();
						if text.starts_with("[Context Rollup —") {
							is_rollup = true;
							let parsed = parse_existing_rollup(text);
							accumulated_prior_count += parsed.prior_count;
							for req in parsed.user_requests {
								let req = if compact_rollup {
									preview_single_line(&req, 60)
								} else {
									req
								};
								if !user_requests.contains(&req) {
									user_requests.push(req);
								}
							}
							files_modified.extend(parsed.files_modified);
							for sub in parsed.subtasks {
								if !subtasks.contains(&sub) {
									subtasks.push(sub);
								}
							}
							if parsed.had_verification {
								had_verification = true;
							}
						} else if !text.is_empty() {
							let preview = preview_single_line(
								text,
								if compact_rollup { 60 } else { 90 },
							);
							if !user_requests.contains(&preview) {
								user_requests.push(preview);
							}
						}
					}
				}
				if !is_rollup {
					non_rollup_evicted_count += 1;
				}
			}
			Message::Assistant(asst) => {
				non_rollup_evicted_count += 1;
				for item in &asst.content {
					if let rig::message::AssistantContent::ToolCall(tc) = item {
						let name = tc.function.name.as_ref();
						if name == "cargo_check"
							|| name == "cargo_test"
							|| name == "cargo_verify"
						{
							had_verification = true;
						} else if name == "delegate_task" {
							if let Some(serde_json::Value::String(t)) =
								tc.function.arguments.get("task")
							{
								let preview = preview_single_line(
									t,
									if compact_rollup { 60 } else { 80 },
								);
								if !subtasks.contains(&preview) {
									subtasks.push(preview);
								}
							}
							if let Some(serde_json::Value::Array(tasks)) =
								tc.function.arguments.get("tasks")
							{
								for task in tasks {
									if let serde_json::Value::String(t) = task {
										let preview = preview_single_line(
											t,
											if compact_rollup { 60 } else { 80 },
										);
										if !subtasks.contains(&preview) {
											subtasks.push(preview);
										}
									}
								}
							}
						} else if (name == "patch_lines"
							|| name == "write_file"
							|| name == "append_file")
							&& let Some(serde_json::Value::String(f)) =
								tc.function.arguments.get("file")
						{
							files_modified.insert(f.clone());
						} else if name == "move_file"
							&& let Some(serde_json::Value::String(f)) =
								tc.function.arguments.get("to")
						{
							files_modified.insert(f.clone());
						}
					}
				}
			}
			_ => {
				non_rollup_evicted_count += 1;
			}
		}
	}

	let total_count = accumulated_prior_count + non_rollup_evicted_count;
	let mut lines = Vec::new();
	lines.push(format!(
		"[Context Rollup — {total_count} prior message(s) compacted to conserve tokens]"
	));

	if !user_requests.is_empty() {
		lines.push("• Compacted User Requests:".to_string());
		if compact_rollup {
			if user_requests.len() <= 4 {
				for req in &user_requests {
					lines.push(format!("  - {req}"));
				}
			} else {
				lines.push(format!("  - {}", user_requests[0]));
				lines.push(format!(
					"  - ... ({} intermediate requests)",
					user_requests.len() - 4
				));
				for req in user_requests.iter().skip(user_requests.len() - 3) {
					lines.push(format!("  - {req}"));
				}
			}
		} else if user_requests.len() <= 8 {
			for req in &user_requests {
				lines.push(format!("  - {req}"));
			}
		} else {
			for req in user_requests.iter().take(3) {
				lines.push(format!("  - {req}"));
			}
			lines.push(format!(
				"  - ... ({} intermediate requests)",
				user_requests.len() - 8
			));
			for req in user_requests.iter().skip(user_requests.len() - 5) {
				lines.push(format!("  - {req}"));
			}
		}
	}

	if !files_modified.is_empty() {
		lines.push("• Workspace Files Modified:".to_string());
		if compact_rollup && files_modified.len() > 8 {
			for file in files_modified.iter().take(8) {
				lines.push(format!("  - {file}"));
			}
			lines.push(format!(
				"  - ... (+{} more files)",
				files_modified.len() - 8
			));
		} else {
			for file in &files_modified {
				lines.push(format!("  - {file}"));
			}
		}
	}

	if !subtasks.is_empty() {
		lines.push("• Delegated Subtasks Completed:".to_string());
		if compact_rollup && subtasks.len() > 3 {
			for sub in subtasks.iter().take(3) {
				lines.push(format!("  - {sub}"));
			}
			lines.push(format!("  - ... (+{} more subtasks)", subtasks.len() - 3));
		} else {
			for sub in &subtasks {
				lines.push(format!("  - {sub}"));
			}
		}
	}

	if had_verification {
		lines.push("• Verification: Completed Cargo check/test suites.".to_string());
	}

	Some(lines.join("\n"))
}
