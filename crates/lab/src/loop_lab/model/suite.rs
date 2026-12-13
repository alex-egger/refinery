//! Input contracts: benchmark suites, cases, and candidate configurations.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use refinery_tools::workspace::content_revision;

use super::validate::{
	normalize_allowed_paths, validate_cost, validate_nonempty, validate_optional_text,
	validate_safe_token,
};
use super::{
	LAB_SCHEMA_VERSION, MAX_CASES, MAX_FILTER_CHARS, MAX_GOAL_CHARS, MAX_ID_CHARS,
	MAX_NAME_CHARS, MAX_REPETITIONS, MAX_SUFFIX_CHARS, MAX_TEMPLATE_CHARS, MAX_TIMEOUT_SECS,
	MAX_TOKEN_CHARS, MAX_TOKENS, MAX_TURNS,
};
use refinery_base::Error;
use refinery_base::error::Context as _;

/// Versioned definition of a Loop Lab benchmark suite (usually `suite.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LabSuite {
	pub schema_version: u32,
	pub name: String,
	pub repetitions: u32,
	pub timeout_secs: u64,
	pub max_total_cost_usd: f64,
	pub cases: Vec<LabCase>,
}

/// One deterministic fixture/task inside a [`LabSuite`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LabCase {
	pub id: String,
	pub template: String,
	pub goal: String,
	pub allowed_paths: Vec<String>,
	#[serde(default)]
	pub cargo_test_filter: Option<String>,
	/// A second Cargo test filter the agent is never told about and never sees.
	///
	/// Without it a verified patch only proves the agent satisfied the test it was shown, which
	/// is the one thing a candidate that games the fixture can always do.
	pub held_out_filter: String,
}

impl LabCase {
	pub(crate) fn validate(&mut self) -> Result<(), Error> {
		self.id = self.id.trim().to_string();
		validate_safe_token("case.id", &self.id, MAX_ID_CHARS)?;
		self.template = self.template.trim().to_string();
		validate_nonempty("case.template", &self.template, MAX_TEMPLATE_CHARS, false)?;
		self.goal = self.goal.trim().to_string();
		validate_nonempty("case.goal", &self.goal, MAX_GOAL_CHARS, true)?;
		self.allowed_paths = normalize_allowed_paths(&self.allowed_paths)?;
		if let Some(filter) = self.cargo_test_filter.as_mut() {
			*filter = filter.trim().to_string();
			validate_nonempty("case.cargo_test_filter", filter, MAX_FILTER_CHARS, false)?;
			if filter.starts_with('-') {
				return Err("case.cargo_test_filter must not start with `-`".into());
			}
		}
		self.held_out_filter = self.held_out_filter.trim().to_string();
		validate_nonempty(
			"case.held_out_filter",
			&self.held_out_filter,
			MAX_FILTER_CHARS,
			false,
		)?;
		if self.held_out_filter.starts_with('-') {
			return Err("case.held_out_filter must not start with `-`".into());
		}
		if self.cargo_test_filter.as_deref() == Some(self.held_out_filter.as_str()) {
			return Err(
				"case.held_out_filter must differ from case.cargo_test_filter: a held-out test the agent was shown holds out nothing"
					.into(),
			);
		}
		Ok(())
	}
}

impl LabSuite {
	pub(crate) fn validate(&mut self) -> Result<(), Error> {
		if self.schema_version != LAB_SCHEMA_VERSION {
			return Err(format!(
				"unsupported LabSuite schema_version {}; expected {LAB_SCHEMA_VERSION}",
				self.schema_version
			)
			.into());
		}
		self.name = self.name.trim().to_string();
		validate_nonempty("name", &self.name, MAX_NAME_CHARS, false)?;
		if !(1..=MAX_REPETITIONS).contains(&self.repetitions) {
			return Err(format!("repetitions must be within 1..={MAX_REPETITIONS}").into());
		}
		if !(1..=MAX_TIMEOUT_SECS).contains(&self.timeout_secs) {
			return Err(format!("timeout_secs must be within 1..={MAX_TIMEOUT_SECS}").into());
		}
		validate_cost("max_total_cost_usd", self.max_total_cost_usd, false)?;
		if self.cases.is_empty() || self.cases.len() > MAX_CASES {
			return Err(
				format!("cases must contain between 1 and {MAX_CASES} entries").into(),
			);
		}
		let mut ids = BTreeSet::new();
		for case in &mut self.cases {
			case.validate()?;
			if !ids.insert(case.id.clone()) {
				return Err(format!("duplicate case id `{}`", case.id).into());
			}
		}
		Ok(())
	}

	/// Stable FNV-1a fingerprint over canonical semantic JSON. Case order, path order, and
	/// incidental whitespace do not affect it; the validated (trimmed/normalized) values do.
	pub(crate) fn fingerprint(&self) -> Result<String, Error> {
		let mut normalized = self.clone();
		normalized.validate()?;
		let mut cases = Vec::with_capacity(normalized.cases.len());
		for case in &normalized.cases {
			let mut paths = case.allowed_paths.clone();
			paths.sort();
			paths.dedup();
			let mut entry = BTreeMap::new();
			entry.insert("allowed_paths".to_string(), json!(paths));
			entry.insert(
				"cargo_test_filter".to_string(),
				json!(case.cargo_test_filter),
			);
			entry.insert("goal".to_string(), json!(case.goal));
			entry.insert("held_out_filter".to_string(), json!(case.held_out_filter));
			entry.insert("id".to_string(), json!(case.id));
			entry.insert("template".to_string(), json!(case.template));
			cases.push(Value::Object(entry.into_iter().collect()));
		}
		cases.sort_by(|left, right| left["id"].as_str().cmp(&right["id"].as_str()));
		let mut canonical = BTreeMap::new();
		canonical.insert("cases".to_string(), json!(cases));
		canonical.insert(
			"max_total_cost_usd".to_string(),
			json!(normalized.max_total_cost_usd),
		);
		canonical.insert("name".to_string(), json!(normalized.name));
		canonical.insert("repetitions".to_string(), json!(normalized.repetitions));
		canonical.insert("schema_version".to_string(), json!(LAB_SCHEMA_VERSION));
		canonical.insert("timeout_secs".to_string(), json!(normalized.timeout_secs));
		let encoded = serde_json::to_string(&canonical)?;
		Ok(content_revision(&encoded))
	}
}

/// Versioned definition of one agent candidate (usually `candidate.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CandidateConfig {
	pub schema_version: u32,
	pub name: String,
	pub model: String,
	pub max_turns: usize,
	#[serde(default)]
	pub max_tokens: Option<u64>,
	pub max_cost_usd: f64,
	#[serde(default)]
	pub prompt_suffix: Option<String>,
}

impl CandidateConfig {
	pub(crate) fn validate(&mut self) -> Result<(), Error> {
		if self.schema_version != LAB_SCHEMA_VERSION {
			return Err(format!(
				"unsupported CandidateConfig schema_version {}; expected {LAB_SCHEMA_VERSION}",
				self.schema_version
			)
			.into());
		}
		self.name = self.name.trim().to_string();
		validate_nonempty("name", &self.name, MAX_NAME_CHARS, false)?;
		self.model = self.model.trim().to_string();
		validate_nonempty("model", &self.model, MAX_TOKEN_CHARS, false)?;
		self.model
			.parse::<refinery_base::ModelSpec>()
			.context("model")?;
		if !(1..=MAX_TURNS).contains(&self.max_turns) {
			return Err(format!("max_turns must be within 1..={MAX_TURNS}").into());
		}
		if let Some(tokens) = self.max_tokens
			&& (tokens == 0 || tokens > MAX_TOKENS)
		{
			return Err(format!("max_tokens must be within 1..={MAX_TOKENS}").into());
		}
		validate_cost("max_cost_usd", self.max_cost_usd, false)?;
		if let Some(suffix) = self.prompt_suffix.as_mut() {
			if suffix.trim().is_empty() {
				return Err("prompt_suffix must not be blank".into());
			}
			validate_optional_text("prompt_suffix", suffix, MAX_SUFFIX_CHARS, true)?;
		}
		Ok(())
	}

	/// Stable FNV-1a fingerprint over canonical semantic JSON of the validated configuration.
	pub(crate) fn fingerprint(&self) -> Result<String, Error> {
		let mut normalized = self.clone();
		normalized.validate()?;
		let mut canonical = BTreeMap::new();
		canonical.insert("max_cost_usd".to_string(), json!(normalized.max_cost_usd));
		canonical.insert("max_tokens".to_string(), json!(normalized.max_tokens));
		canonical.insert("max_turns".to_string(), json!(normalized.max_turns));
		canonical.insert("model".to_string(), json!(normalized.model));
		canonical.insert("name".to_string(), json!(normalized.name));
		canonical.insert("prompt_suffix".to_string(), json!(normalized.prompt_suffix));
		canonical.insert("schema_version".to_string(), json!(LAB_SCHEMA_VERSION));
		let encoded = serde_json::to_string(&canonical)?;
		Ok(content_revision(&encoded))
	}
}

// ---------------------------------------------------------------------------
// Observed trial evidence
// ---------------------------------------------------------------------------
