//! Versioned, deliberately narrow change contracts: what `/proofpatch run` in the agent and
//! the ProofPatch benches in the lab hand a convoy, and what compiles into its dispatch.
//!
//! Arbitrary shell commands, wall-clock deadlines, and dollar budgets are not accepted here yet:
//! v1 only exposes controls that the existing Convoy/Refinery runtime actually enforces.
//!
//! Submodules:
//! - [`io`]: The bounded reader a contract is read with, from the directory of the command.

use std::{
	collections::BTreeSet,
	path::{Component, Path},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use refinery_budget::{DEFAULT_SUBAGENT_MAX_TURNS, MAX_SUBAGENT_TURNS_CEILING};
use refinery_tools::workspace::{content_revision, is_secret_path};

pub mod io;

use io::{current_root, read_bounded_regular};
use refinery_base::Error;
use refinery_base::error::Context as _;

pub const CHANGE_SPEC_SCHEMA_VERSION: u32 = 1;
pub const STANDARD_ACCEPTANCE: [&str; 3] = [
	"Pass `cargo fmt`.",
	"Pass `cargo check --all-targets`.",
	"Pass the full `cargo test` suite.",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Acceptance {
	/// Optional focused `cargo_test(filter)` gate run after the mandatory full suite.
	pub test_filter: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeSpec {
	pub schema_version: u32,
	pub title: String,
	pub goal: String,
	pub allowed_paths: Vec<String>,
	#[serde(default = "default_max_turns")]
	pub max_turns: usize,
	#[serde(default)]
	pub allow_host_commit: bool,
	#[serde(default)]
	pub acceptance: Acceptance,
}

const fn default_max_turns() -> usize {
	DEFAULT_SUBAGENT_MAX_TURNS
}

impl ChangeSpec {
	pub fn validate(&mut self) -> Result<(), Error> {
		if self.schema_version != CHANGE_SPEC_SCHEMA_VERSION {
			return Err(format!(
				"unsupported ChangeSpec schema_version {}; expected {CHANGE_SPEC_SCHEMA_VERSION}",
				self.schema_version
			)
			.into());
		}
		self.title = self.title.trim().to_string();
		self.goal = self.goal.trim().to_string();
		validate_bounded_text("title", &self.title, 120, false)?;
		validate_bounded_text("goal", &self.goal, 4_000, true)?;
		if self.allowed_paths.is_empty() || self.allowed_paths.len() > 32 {
			return Err("allowed_paths must contain between 1 and 32 paths".into());
		}
		let mut seen = BTreeSet::new();
		let mut normalized = Vec::with_capacity(self.allowed_paths.len());
		for path in &self.allowed_paths {
			let path = normalize_scope(path)?;
			if !seen.insert(path.clone()) {
				return Err(format!("duplicate allowed_paths entry `{path}`").into());
			}
			normalized.push(path);
		}
		self.allowed_paths = normalized;
		if self.max_turns == 0 || self.max_turns > MAX_SUBAGENT_TURNS_CEILING {
			return Err(
				format!("max_turns must be within 1..={MAX_SUBAGENT_TURNS_CEILING}").into(),
			);
		}
		if let Some(filter) = &mut self.acceptance.test_filter {
			*filter = filter.trim().to_string();
			validate_bounded_text("acceptance.test_filter", filter, 200, false)?;
		}
		Ok(())
	}

	/// Stable semantic fingerprint of the parsed spec, not of incidental TOML formatting.
	/// FNV-1a is used for drift detection only; this is not a security signature.
	pub fn fingerprint(&self) -> Result<String, Error> {
		let canonical = serde_json::to_string(self)?;
		Ok(content_revision(&canonical))
	}

	pub fn acceptance_contract(&self) -> Vec<String> {
		let mut acceptance = STANDARD_ACCEPTANCE
			.iter()
			.map(|s| (*s).to_string())
			.collect::<Vec<_>>();
		if let Some(filter) = &self.acceptance.test_filter {
			acceptance.push(format!(
				"After the full suite, pass `cargo_test(filter: \"{filter}\")`."
			));
		}
		acceptance
	}
}

fn validate_bounded_text(
	field: &str,
	value: &str,
	max_chars: usize,
	allow_newlines: bool,
) -> Result<(), Error> {
	if value.is_empty() {
		return Err(format!("{field} must not be empty").into());
	}
	if value.chars().count() > max_chars {
		return Err(format!("{field} exceeds the {max_chars}-character limit").into());
	}
	if value.chars().any(|c| c == '\0') {
		return Err(format!("{field} contains a forbidden control character").into());
	}
	if !allow_newlines && (value.contains('\n') || value.contains('\r')) {
		return Err(format!("{field} must be a single line").into());
	}
	Ok(())
}

fn normalize_scope(raw: &str) -> Result<String, Error> {
	let raw = raw.trim();
	if raw.is_empty() || raw.chars().count() > 240 {
		return Err("each allowed path must contain 1..=240 characters".into());
	}
	if raw.contains('\\') || raw.contains('*') || raw.contains('\0') {
		return Err(format!("allowed path `{raw}` contains a forbidden character").into());
	}
	let path = Path::new(raw);
	if path.is_absolute() {
		return Err(format!("allowed path `{raw}` must be workspace-relative").into());
	}
	let mut parts = Vec::new();
	for component in path.components() {
		match component {
			Component::Normal(part) => {
				let part = part
					.to_str()
					.ok_or_else(|| format!("allowed path `{raw}` is not valid UTF-8"))?;
				if part == ".git" || part == "config.json" || is_secret_path(Path::new(part)) {
					return Err(format!("allowed path `{raw}` targets protected state").into());
				}
				parts.push(part);
			}
			Component::CurDir
			| Component::ParentDir
			| Component::RootDir
			| Component::Prefix(_) => {
				return Err(format!(
					"allowed path `{raw}` must not contain `.`, `..`, roots, or prefixes"
				)
				.into());
			}
		}
	}
	if parts.is_empty() {
		return Err(format!("allowed path `{raw}` is empty").into());
	}
	Ok(parts.join("/"))
}

pub fn parse_change_spec(raw: &str) -> Result<ChangeSpec, Error> {
	let mut spec: ChangeSpec = toml::from_str(raw).context("invalid ChangeSpec TOML")?;
	spec.validate()?;
	Ok(spec)
}

pub fn compile_change_spec(spec: &ChangeSpec, dispatch: bool) -> Result<Value, Error> {
	let mut normalized = spec.clone();
	normalized.validate()?;
	let landing_instruction = if normalized.allow_host_commit {
		"Automatic Refinery may verify and land the committed branch."
	} else {
		"manual_landing=true: do not land on the host; leave ReadyForRefinery for explicit operator `/refinery` approval."
	};
	let prompt = format!(
		"ProofPatch ChangeSpec v{CHANGE_SPEC_SCHEMA_VERSION}\nGoal: {}\nAllowed paths: {}\n{}\nRun cargo fmt, cargo check --all-targets, and the full cargo test suite before completion. {}",
		normalized.goal,
		normalized.allowed_paths.join(", "),
		normalized.acceptance_contract().join(" "),
		landing_instruction,
	);
	Ok(json!({
		"action": "create",
		"title": normalized.title,
		"goal": normalized.goal,
		"dispatch": dispatch,
		"json_output": true,
		"summary_only": false,
		"tasks": [{
			"id": "change",
			"title": normalized.title,
			"prompt": prompt,
			"role": "polecat",
			"depends_on": [],
			"touch_paths": normalized.allowed_paths,
			"acceptance_filter": normalized.acceptance.test_filter,
			"max_turns": normalized.max_turns,
			"contract": {
				"objective": normalized.goal,
				"acceptance": normalized.acceptance_contract(),
				"manual_landing": !normalized.allow_host_commit,
			},
			"autonomy": {
				"max_depth": 1,
				"may_delegate": false,
				"max_turns": normalized.max_turns,
			}
		}]
	}))
}

/// The contract at `raw_path`, read from the directory the command was run in: a relative path
/// is under it, and the reader's limits are the reader's to say.
pub fn load_change_spec(raw_path: &str) -> Result<ChangeSpec, Error> {
	let root = current_root()?;
	let raw = read_bounded_regular(&root, raw_path)?;
	parse_change_spec(&raw)
}

#[cfg(test)]
mod tests;
