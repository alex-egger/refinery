//! What the evicted messages add up to: the user's requests, the files that were touched, the
//! subtasks that were delegated, and whether anything was verified.

use std::collections::BTreeSet;

use rig::message::{AssistantContent, Message, UserContent};

use super::parse::{ParsedRollup, parse_existing_rollup};
use crate::agent::commands::summary::preview_single_line;

/// Everything one compaction has to say about the messages it evicts.
#[derive(Default)]
pub(super) struct RollupFacts {
	pub(super) user_requests: Vec<String>,
	pub(super) files_modified: BTreeSet<String>,
	pub(super) subtasks: Vec<String>,
	pub(super) had_verification: bool,
	/// Messages an earlier rollup in the transcript already stood in for.
	prior_count: usize,
	/// Messages evicted now that were not themselves a rollup.
	non_rollup_evicted: usize,
}

impl RollupFacts {
	/// Fold every evicted message into one set of facts.
	pub(super) fn from_evicted(evicted: &[Message], compact_rollup: bool) -> Self {
		let mut facts = Self::default();
		for msg in evicted {
			facts.absorb(msg, compact_rollup);
		}
		facts
	}

	/// How many messages the rollup stands in for: those evicted now, plus every one an earlier
	/// rollup already accounted for.
	pub(super) fn total_count(&self) -> usize {
		self.prior_count + self.non_rollup_evicted
	}

	fn absorb(&mut self, msg: &Message, compact_rollup: bool) {
		match msg {
			Message::User { content } => {
				let mut is_rollup = false;
				for item in content {
					if let UserContent::Text(t) = item {
						let text = t.text.trim();
						if text.starts_with("[Context Rollup —") {
							is_rollup = true;
							self.absorb_rollup(parse_existing_rollup(text), compact_rollup);
						} else if !text.is_empty() {
							self.push_request(text, compact_rollup);
						}
					}
				}
				if !is_rollup {
					self.non_rollup_evicted += 1;
				}
			}
			Message::Assistant(asst) => {
				self.non_rollup_evicted += 1;
				for item in &asst.content {
					if let AssistantContent::ToolCall(tc) = item {
						self.absorb_tool_call(
							tc.function.name.as_ref(),
							&tc.function.arguments,
							compact_rollup,
						);
					}
				}
			}
			_ => {
				self.non_rollup_evicted += 1;
			}
		}
	}

	/// Carry forward what an earlier rollup said, so a second compaction does not lose it.
	fn absorb_rollup(&mut self, parsed: ParsedRollup, compact_rollup: bool) {
		self.prior_count += parsed.prior_count;
		for req in parsed.user_requests {
			self.push_carried_request(req, compact_rollup);
		}
		self.files_modified.extend(parsed.files_modified);
		for sub in parsed.subtasks {
			if !self.subtasks.contains(&sub) {
				self.subtasks.push(sub);
			}
		}
		if parsed.had_verification {
			self.had_verification = true;
		}
	}

	/// Read what one tool call did: a verification run, a delegation, or a file it wrote.
	fn absorb_tool_call(
		&mut self,
		name: &str,
		arguments: &serde_json::Map<String, serde_json::Value>,
		compact_rollup: bool,
	) {
		if name == "cargo_check" || name == "cargo_test" || name == "cargo_verify" {
			self.had_verification = true;
		} else if name == "delegate_task" {
			if let Some(serde_json::Value::String(t)) = arguments.get("task") {
				self.push_subtask(t, compact_rollup);
			}
			if let Some(serde_json::Value::Array(tasks)) = arguments.get("tasks") {
				for task in tasks {
					if let serde_json::Value::String(t) = task {
						self.push_subtask(t, compact_rollup);
					}
				}
			}
		} else if (name == "patch_lines" || name == "write_file" || name == "append_file")
			&& let Some(serde_json::Value::String(f)) = arguments.get("file")
		{
			self.files_modified.insert(f.clone());
		} else if name == "move_file"
			&& let Some(serde_json::Value::String(f)) = arguments.get("to")
		{
			self.files_modified.insert(f.clone());
		}
	}

	/// A request an earlier rollup already carried: kept whole unless the rollup is compact.
	fn push_carried_request(&mut self, req: String, compact_rollup: bool) {
		let req = if compact_rollup {
			preview_single_line(&req, 60)
		} else {
			req
		};
		if !self.user_requests.contains(&req) {
			self.user_requests.push(req);
		}
	}

	/// A request evicted now: always cut to one line, shorter when the rollup is compact.
	fn push_request(&mut self, text: &str, compact_rollup: bool) {
		let preview = preview_single_line(text, if compact_rollup { 60 } else { 90 });
		if !self.user_requests.contains(&preview) {
			self.user_requests.push(preview);
		}
	}

	fn push_subtask(&mut self, task: &str, compact_rollup: bool) {
		let preview = preview_single_line(task, if compact_rollup { 60 } else { 80 });
		if !self.subtasks.contains(&preview) {
			self.subtasks.push(preview);
		}
	}
}
