//! Pure, deterministic compiler for bounded Convoy task packets and context manifests.
//!
//! No file IO and no path resolution happen here: the caller supplies a [`Convoy`] snapshot and
//! one [`ConvoyTask`], and this module produces bounded, serde-able inputs plus a prompt that
//! preserves the established Convoy/task headers. Oversized legacy artifact summaries are
//! clipped here before they can enter a worker prompt.

use serde::{Deserialize, Serialize};

use refinery_base::SwarmRole;

use super::convoy::{Convoy, ConvoyTask};
use super::worker_result::{WORKER_RESULT_MARKER, clip_chars};

const FIELD_MAX_CHARS: usize = 512;
const CONTEXT_MAX_ENTRIES: usize = 12;
const CONTEXT_DETAIL_MAX_CHARS: usize = 240;
const CONTEXT_LABEL_MAX_CHARS: usize = 120;
const MAX_TOUCH_PATH_ENTRIES: usize = 8;
const PROMPT_MAX_CHARS: usize = 6000;
const MIN_DEPENDENCY_CONTEXT_CHARS: usize = 48;
const MAX_ACCEPTANCE_CRITERIA: usize = 8;
const ACCEPTANCE_CRITERION_MAX_CHARS: usize = CONTEXT_DETAIL_MAX_CHARS;
const MAX_FEEDBACK_ENTRIES: usize = 3;
const FEEDBACK_ENTRY_MAX_CHARS: usize = 480;
const FEEDBACK_BLOCK_MAX_CHARS: usize = 1500;

const LEAD_CONTRACT: &str = "Spawn child tasks with delegate_task or swarm_orchestrate, wait for every descendant to finish, synthesize their results, and only then complete this task. Do not claim completion while children remain queued/running.";
const WORKER_RESULT_CONTRACT: &str = "Make the LAST output section `[[WORKER_RESULT]]` followed by a fenced json object with `status` (`complete` or `blocked`), `summary`, `findings`, `changed_files`, and `verification`. Do not add prose after that object.";

/// Bounded task fields forwarded to a worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPacket {
	pub id: String,
	pub title: String,
	/// Convoy identifier; retained so the compiled prompt keeps the Convoy identity header.
	#[serde(default)]
	pub convoy_id: String,
	/// Convoy title; retained so the compiled prompt keeps the Convoy identity header.
	#[serde(default)]
	pub convoy_title: String,
	pub goal: String,
	pub instructions: String,
	/// Bounded statement of what the task must achieve (from its effective contract).
	#[serde(default)]
	pub objective: String,
	/// Up to eight bounded criteria from the effective contract.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub acceptance_criteria: Vec<String>,
	pub acceptance: String,
	/// Newest-last feedback the next attempt must read (Refinery rejections, restart recovery).
	///
	/// Kept out of `instructions` on purpose: `instructions` is clipped to `FIELD_MAX_CHARS`, so
	/// feedback folded into the prompt was truncated before a worker could act on it.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub prior_feedback: Vec<String>,
}

/// Category of a bounded context fragment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextKind {
	TouchPath,
	AcceptanceFilter,
	Dependency,
	RoleContract,
}

/// One bounded, deterministic context fragment attached to a task packet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextEntry {
	pub kind: ContextKind,
	pub label: String,
	pub detail: String,
}

/// Deduplicated, sorted, bounded context attached to a task packet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextManifest {
	pub entries: Vec<ContextEntry>,
}

impl TaskPacket {
	/// Pure constructor from a Convoy snapshot and one of its tasks.
	pub fn from_convoy(convoy: &Convoy, task: &ConvoyTask) -> Self {
		let contract = task.effective_contract();
		let objective = if contract.objective.trim().is_empty() {
			task.title.as_str()
		} else {
			contract.objective.as_str()
		};
		Self {
			id: clean(&task.id, FIELD_MAX_CHARS),
			title: clean(&task.title, FIELD_MAX_CHARS),
			convoy_id: clean(&convoy.id, FIELD_MAX_CHARS),
			convoy_title: clean(&convoy.title, FIELD_MAX_CHARS),
			goal: clean(&convoy.goal, FIELD_MAX_CHARS),
			instructions: clean(&task.prompt, FIELD_MAX_CHARS),
			objective: clean(objective, FIELD_MAX_CHARS),
			acceptance_criteria: contract
				.acceptance
				.iter()
				.take(MAX_ACCEPTANCE_CRITERIA)
				.map(|criterion| clean(criterion, ACCEPTANCE_CRITERION_MAX_CHARS))
				.filter(|criterion| !criterion.is_empty())
				.collect(),
			acceptance: task
				.acceptance_filter
				.as_deref()
				.map(|filter| clean(filter, FIELD_MAX_CHARS))
				.unwrap_or_default(),
			prior_feedback: bound_feedback(
				task.prior_feedback
					.iter()
					.map(|entry| entry.detail.as_str()),
			),
		}
	}

	/// Clip every field to its bound (idempotent).
	pub fn normalized(mut self) -> Self {
		self.id = clean(&self.id, FIELD_MAX_CHARS);
		self.title = clean(&self.title, FIELD_MAX_CHARS);
		self.convoy_id = clean(&self.convoy_id, FIELD_MAX_CHARS);
		self.convoy_title = clean(&self.convoy_title, FIELD_MAX_CHARS);
		self.goal = clean(&self.goal, FIELD_MAX_CHARS);
		self.instructions = clean(&self.instructions, FIELD_MAX_CHARS);
		self.acceptance = clean(&self.acceptance, FIELD_MAX_CHARS);
		self.objective = clean(&self.objective, FIELD_MAX_CHARS);
		self.acceptance_criteria = self
			.acceptance_criteria
			.iter()
			.take(MAX_ACCEPTANCE_CRITERIA)
			.map(|criterion| clean(criterion, ACCEPTANCE_CRITERION_MAX_CHARS))
			.filter(|criterion| !criterion.is_empty())
			.collect();
		self.prior_feedback = bound_feedback(self.prior_feedback.iter().map(String::as_str));
		self
	}

	/// Deterministically render the packet and its context into a bounded worker prompt.
	pub fn render(&self, context: &ContextManifest) -> String {
		render_task_packet(self, context)
	}
}

impl ContextManifest {
	/// Pure constructor from a Convoy snapshot and one of its tasks.
	pub fn from_convoy(convoy: &Convoy, task: &ConvoyTask) -> Self {
		let mut entries = Vec::new();

		for path in task.touch_paths.iter().take(MAX_TOUCH_PATH_ENTRIES) {
			let path = clean(path, CONTEXT_LABEL_MAX_CHARS);
			if !path.is_empty() {
				entries.push(ContextEntry {
					kind: ContextKind::TouchPath,
					label: path.clone(),
					detail: path,
				});
			}
		}
		if let Some(filter) = &task.acceptance_filter {
			let filter = clean(filter, CONTEXT_DETAIL_MAX_CHARS);
			if !filter.is_empty() {
				entries.push(ContextEntry {
					kind: ContextKind::AcceptanceFilter,
					label: "acceptance_filter".to_string(),
					detail: filter,
				});
			}
		}
		if matches!(task.role, SwarmRole::ConvoyLead | SwarmRole::RigLead) {
			entries.push(ContextEntry {
				kind: ContextKind::RoleContract,
				label: "lead_contract".to_string(),
				detail: LEAD_CONTRACT.to_string(),
			});
		}
		for dep_id in &task.depends_on {
			let label = clean(dep_id, CONTEXT_LABEL_MAX_CHARS);
			let detail = match convoy.tasks.iter().find(|dep| &dep.id == dep_id) {
				Some(dep) => {
					let branch_note = match (&dep.branch, &dep.commit_sha) {
						(Some(branch), Some(sha)) => {
							format!(
								" (branch `{branch}`, commit `{}`)",
								sha.chars().take(10).collect::<String>()
							)
						}
						(Some(branch), None) => format!(" (branch `{branch}`)"),
						_ => String::new(),
					};
					let summary = dep
						.artifact_summary
						.as_deref()
						.unwrap_or("(completed with no summary)");
					clean(
						&format!(
							"{}{}: {}",
							dep.title,
							branch_note,
							summary.replace('\n', " ")
						),
						CONTEXT_DETAIL_MAX_CHARS,
					)
				}
				None => "(dependency not found in convoy snapshot)".to_string(),
			};
			entries.push(ContextEntry {
				kind: ContextKind::Dependency,
				label,
				detail,
			});
		}
		Self::normalized(entries)
	}

	/// Sort, deduplicate, bound, and cap context entries (dependencies are dropped first).
	pub fn normalized(entries: Vec<ContextEntry>) -> Self {
		let mut normalized: Vec<ContextEntry> = entries
			.into_iter()
			.map(|entry| ContextEntry {
				kind: entry.kind,
				label: clean(&entry.label, CONTEXT_LABEL_MAX_CHARS),
				detail: clean(&entry.detail, CONTEXT_DETAIL_MAX_CHARS),
			})
			.filter(|entry| !entry.label.is_empty() && !entry.detail.is_empty())
			.collect();
		normalized.sort_by(|a, b| context_order(a).cmp(&context_order(b)));
		normalized
			.dedup_by(|a, b| a.kind == b.kind && a.label == b.label && a.detail == b.detail);

		let mut kept: Vec<ContextEntry> = normalized
			.iter()
			.filter(|entry| entry.kind != ContextKind::Dependency)
			.take(CONTEXT_MAX_ENTRIES)
			.cloned()
			.collect();
		for entry in normalized
			.iter()
			.filter(|entry| entry.kind == ContextKind::Dependency)
		{
			if kept.len() >= CONTEXT_MAX_ENTRIES {
				break;
			}
			kept.push(entry.clone());
		}
		kept.sort_by(|a, b| context_order(a).cmp(&context_order(b)));
		Self { entries: kept }
	}
}

/// Normalize a task packet assembled from arbitrary inputs.
pub(crate) fn normalize_task_packet(packet: TaskPacket) -> TaskPacket {
	packet.normalized()
}

/// Normalize an arbitrary context manifest.
pub(crate) fn normalize_context_manifest(entries: Vec<ContextEntry>) -> ContextManifest {
	ContextManifest::normalized(entries)
}

/// Compile a bounded prompt from a Convoy snapshot and one task.
pub(crate) fn compile_task_packet_prompt(convoy: &Convoy, task: &ConvoyTask) -> String {
	let packet = normalize_task_packet(TaskPacket::from_convoy(convoy, task));
	let context =
		normalize_context_manifest(ContextManifest::from_convoy(convoy, task).entries);
	packet.render(&context)
}

/// Render a bounded prompt while keeping identity, contract, instructions, and the result contract.
pub(crate) fn render_task_packet(packet: &TaskPacket, context: &ContextManifest) -> String {
	let packet = packet.clone().normalized();
	let context = ContextManifest::normalized(context.entries.clone());

	let identity = format!(
		"### Convoy `{}` — {}\nGoal: {}\nTask `{}`: {}\n",
		packet.convoy_id, packet.convoy_title, packet.goal, packet.id, packet.title
	);
	let touch_paths: Vec<&str> = context
		.entries
		.iter()
		.filter(|entry| entry.kind == ContextKind::TouchPath)
		.map(|entry| entry.label.as_str())
		.collect();
	let touch_line = if touch_paths.is_empty() {
		String::new()
	} else {
		format!(
			"Scoped `touch_paths`: `{}` (keep edits strictly inside these paths).\n",
			touch_paths.join("`, `")
		)
	};
	let filter = context
		.entries
		.iter()
		.find(|entry| entry.kind == ContextKind::AcceptanceFilter)
		.map(|entry| entry.detail.as_str())
		.filter(|detail| !detail.is_empty());
	let filter_line = filter.map_or(String::new(), |filter| {
		format!(
			"Acceptance test filter: `{}` (run `cargo_test(filter: \"{}\")` before concluding).\n",
			filter, filter
		)
	});

	let lead_contract = if context
		.entries
		.iter()
		.any(|entry| entry.kind == ContextKind::RoleContract)
	{
		format!("\n#### Lead Contract\n{LEAD_CONTRACT}\n")
	} else {
		String::new()
	};
	let instructions = format!(
		"\n#### Task Instructions\n{}{}",
		lead_contract, packet.instructions
	);
	let feedback_block = render_prior_feedback(&packet.prior_feedback);
	let worker_contract = format!("\n#### Worker Result Contract\n{WORKER_RESULT_CONTRACT}\n");
	let contract_header = "\n#### Task Contract\n";
	let objective_line = format!(
		"Objective: {}\n",
		if packet.objective.is_empty() {
			packet.title.as_str()
		} else {
			packet.objective.as_str()
		}
	);
	// The default legacy criterion merely restates the filter line; do not duplicate it.
	let criteria_lines: Vec<String> = packet
		.acceptance_criteria
		.iter()
		.filter(|criterion| filter.is_none_or(|text| !criterion.contains(text)))
		.map(|criterion| format!("- {criterion}\n"))
		.collect();

	// Mandatory prose (identity, filter, objective, instructions, result contract) is allocated
	// first; touch paths, criteria, and dependency prose are then trimmed in that reverse order.
	let mandatory_chars = identity.chars().count()
		+ filter_line.chars().count()
		+ contract_header.chars().count()
		+ objective_line.chars().count()
		+ instructions.chars().count()
		+ feedback_block.chars().count()
		+ worker_contract.chars().count();
	let mut budget = PROMPT_MAX_CHARS.saturating_sub(mandatory_chars);
	let touch_line = clip_chars(&touch_line, budget.min(touch_line.chars().count()));
	budget = budget.saturating_sub(touch_line.chars().count());
	let criteria_block = render_acceptance_criteria(&criteria_lines, budget);
	budget = budget.saturating_sub(criteria_block.chars().count());

	let dependencies: Vec<&ContextEntry> = context
		.entries
		.iter()
		.filter(|entry| entry.kind == ContextKind::Dependency)
		.collect();
	let dependency_block = render_dependencies(&dependencies, budget);

	let mut rendered = format!(
		"{identity}{touch_line}{filter_line}{contract_header}{objective_line}{criteria_block}{dependency_block}{instructions}{feedback_block}{worker_contract}"
	);
	if rendered.chars().count() > PROMPT_MAX_CHARS {
		// Defensive path: dependency prose is always the first thing sacrificed.
		let tail = format!(
			"{filter_line}{contract_header}{objective_line}{instructions}{feedback_block}{worker_contract}"
		);
		let head_budget = PROMPT_MAX_CHARS.saturating_sub(tail.chars().count());
		rendered = format!("{}{tail}", clip_chars(&identity, head_budget));
	}
	rendered
}

/// Keep only the newest bounded feedback entries, oldest-first within the kept window.
fn bound_feedback<'a>(entries: impl DoubleEndedIterator<Item = &'a str>) -> Vec<String> {
	entries
		.rev()
		.take(MAX_FEEDBACK_ENTRIES)
		.collect::<Vec<_>>()
		.into_iter()
		.rev()
		.map(|detail| clean(detail, FEEDBACK_ENTRY_MAX_CHARS))
		.filter(|detail| !detail.is_empty())
		.collect()
}

/// Render the newest feedback entries in their own mandatory section.
///
/// This is deliberately not folded into `instructions`: that field is clipped to
/// `FIELD_MAX_CHARS`, which previously truncated rejection diagnostics out of the prompt.
fn render_prior_feedback(entries: &[String]) -> String {
	if entries.is_empty() {
		return String::new();
	}
	let mut rendered = String::from(
		"\n#### Prior Feedback\nA previous attempt of this task did not land. The instructions above still apply; correct every failure reported below before concluding.\n",
	);
	for (index, detail) in entries.iter().enumerate() {
		rendered.push_str(&format!(
			"\n##### Feedback {} of {}\n{detail}\n",
			index + 1,
			entries.len()
		));
	}
	clip_chars(&rendered, FEEDBACK_BLOCK_MAX_CHARS)
}

fn render_acceptance_criteria(lines: &[String], budget: usize) -> String {
	if lines.is_empty() {
		return String::new();
	}
	let header = "Acceptance criteria:\n";
	let header_chars = header.chars().count();
	if budget < header_chars {
		return String::new();
	}
	let mut rendered = header.to_string();
	let mut remaining = budget - header_chars;
	for line in lines {
		let line_chars = line.chars().count();
		if line_chars > remaining {
			break;
		}
		rendered.push_str(line);
		remaining -= line_chars;
	}
	if rendered.chars().count() == header_chars {
		String::new()
	} else {
		rendered
	}
}

fn render_dependencies(entries: &[&ContextEntry], budget: usize) -> String {
	let mut rendered = String::new();
	let mut remaining = budget;
	for (index, entry) in entries.iter().enumerate() {
		let line = format!("- **`{}`** {}\n", entry.label, entry.detail);
		let line_chars = line.chars().count();
		if line_chars <= remaining {
			if index == 0 {
				rendered.push_str("\n#### Upstream Dependency Context\n");
			}
			rendered.push_str(&line);
			remaining -= line_chars;
			continue;
		}
		// Spend any leftover budget on a clipped first dependency, then drop the rest.
		if index == 0 && remaining > MIN_DEPENDENCY_CONTEXT_CHARS {
			let overhead = format!("- **`{}`** \n", entry.label).chars().count();
			let allowed = remaining.saturating_sub(overhead + 4);
			if allowed > MIN_DEPENDENCY_CONTEXT_CHARS / 2 {
				rendered.push_str("\n#### Upstream Dependency Context\n");
				rendered.push_str(&format!(
					"- **`{}`** {}\n",
					entry.label,
					clip_chars(&entry.detail, allowed)
				));
			}
		}
		break;
	}
	rendered
}

fn context_order(entry: &ContextEntry) -> (u8, &str, &str) {
	let rank = match entry.kind {
		ContextKind::RoleContract => 0,
		ContextKind::TouchPath => 1,
		ContextKind::AcceptanceFilter => 2,
		ContextKind::Dependency => 3,
	};
	(rank, entry.label.as_str(), entry.detail.as_str())
}

fn clean(text: &str, max: usize) -> String {
	clip_chars(
		text.trim()
			.replace(WORKER_RESULT_MARKER, "[worker result]")
			.trim(),
		max,
	)
}

#[cfg(test)]
mod tests;
