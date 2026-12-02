//! Pure Loop Lab schema: validated benchmark suites, candidate configurations, trial evidence,
//! and honest run summaries.
//!
//! This module performs no agent execution and no workspace mutation. It only parses, validates,
//! and fingerprints data, so a later runner can bind every reported number to a reproducible
//! suite/candidate/fixture identity. All externally parsed types use `deny_unknown_fields` and
//! explicit bounds; fingerprints are FNV-1a over canonical semantic JSON (not security hashes).

use std::{
	collections::{BTreeMap, BTreeSet},
	str::FromStr,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::loop_v1::{proofpatch::ChangeSpec, tools::workspace::content_revision};

/// Only Loop Lab schema version understood by this crate.
pub(crate) const LAB_SCHEMA_VERSION: u32 = 1;
/// Hard ceiling on a raw TOML/JSON input document (1 MiB, matching ProofPatch inputs).
pub(crate) const MAX_RAW_INPUT_BYTES: usize = 1024 * 1024;

const MAX_CASES: usize = 32;
const MAX_REPETITIONS: u32 = 20;
const MAX_TIMEOUT_SECS: u64 = 3600;
const MAX_TURNS: usize = 200;
const MAX_TOKENS: u64 = 10_000_000;
const MAX_TRIALS: usize = MAX_CASES * MAX_REPETITIONS as usize;
const MAX_NAME_CHARS: usize = 80;
const MAX_ID_CHARS: usize = 64;
const MAX_TOKEN_CHARS: usize = 128;
const MAX_GOAL_CHARS: usize = 4_000;
const MAX_TEMPLATE_CHARS: usize = 240;
const MAX_FILTER_CHARS: usize = 200;
const MAX_SUFFIX_CHARS: usize = 2_000;
const MAX_TEXT_CHARS: usize = 400;
const MAX_ARTIFACT_PATH_CHARS: usize = 512;
const MAX_COMMAND_CHARS: usize = 4_096;
const MAX_LOG_CHARS: usize = 64_000;
const MAX_LIST_ITEMS: usize = 1_024;
const MAX_RETRIES: u32 = 1_000;
const MAX_DURATION_MS: u64 = 24 * 60 * 60 * 1_000;
const DEFAULT_HARNESS_VERSION: &str = "unknown";
const DEFAULT_EXECUTOR: &str = "agent_subprocess_v1";

// ---------------------------------------------------------------------------
// Bounded field validation helpers
// ---------------------------------------------------------------------------

fn ensure_bounded_raw(raw: &str) -> Result<(), String> {
	if raw.len() > MAX_RAW_INPUT_BYTES {
		return Err(format!(
			"input document exceeds the {MAX_RAW_INPUT_BYTES}-byte limit"
		));
	}
	Ok(())
}

fn validate_text(
	field: &str,
	value: &str,
	max_chars: usize,
	allow_newlines: bool,
	allow_empty: bool,
) -> Result<(), String> {
	if value.is_empty() {
		return if allow_empty {
			Ok(())
		} else {
			Err(format!("{field} must not be empty"))
		};
	}
	if value.chars().count() > max_chars {
		return Err(format!("{field} exceeds the {max_chars}-character limit"));
	}
	for ch in value.chars() {
		if ch == '\0' {
			return Err(format!("{field} contains a forbidden NUL character"));
		}
		if !allow_newlines && (ch == '\n' || ch == '\r') {
			return Err(format!("{field} must be a single line"));
		}
		if ch.is_control() && ch != '\n' && ch != '\r' && ch != '\t' {
			return Err(format!("{field} contains a forbidden control character"));
		}
	}
	Ok(())
}

fn validate_nonempty(
	field: &str,
	value: &str,
	max_chars: usize,
	multiline: bool,
) -> Result<(), String> {
	validate_text(field, value, max_chars, multiline, false)
}

fn validate_optional_text(
	field: &str,
	value: &str,
	max_chars: usize,
	multiline: bool,
) -> Result<(), String> {
	validate_text(field, value, max_chars, multiline, true)
}

fn validate_artifact_path(field: &str, value: &str, allow_empty: bool) -> Result<(), String> {
	validate_text(field, value, MAX_ARTIFACT_PATH_CHARS, false, allow_empty)
}

/// Case IDs and model names that are safe to pass as CLI arguments or filenames.
fn validate_safe_token(field: &str, value: &str, max_chars: usize) -> Result<(), String> {
	validate_nonempty(field, value, max_chars, false)?;
	let first = value.chars().next().expect("nonempty value");
	if !first.is_ascii_alphanumeric() && first != '_' {
		return Err(format!(
			"{field} must start with an ASCII letter, digit, or `_`"
		));
	}
	if !value
		.chars()
		.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
	{
		return Err(format!(
			"{field} may contain only ASCII letters, digits, `_`, and `-`"
		));
	}
	Ok(())
}

fn validate_cost(field: &str, value: f64, allow_zero: bool) -> Result<(), String> {
	if !value.is_finite() {
		return Err(format!("{field} must be finite"));
	}
	if value < 0.0 || (!allow_zero && value == 0.0) {
		return Err(format!(
			"{field} must be {}",
			if allow_zero {
				"nonnegative"
			} else {
				"positive"
			}
		));
	}
	Ok(())
}

/// Reuse the ProofPatch scope validator instead of duplicating its path rules. A minimal
/// `ChangeSpec` parsed through serde supplies the required dummy title/goal; only the normalized
/// `allowed_paths` are retained here. This keeps Loop Lab scope semantics in lockstep with the
/// paths the runtime actually enforces.
fn normalize_allowed_paths(paths: &[String]) -> Result<Vec<String>, String> {
	if paths.is_empty() || paths.len() > MAX_CASES {
		return Err(format!(
			"allowed_paths must contain between 1 and {MAX_CASES} paths"
		));
	}
	let input = json!({
		"schema_version": LAB_SCHEMA_VERSION,
		"title": "loop lab allowed paths",
		"goal": "validate workspace-relative scope",
		"allowed_paths": paths,
	});
	let mut spec: ChangeSpec = serde_json::from_value(input)
		.map_err(|error| format!("allowed_paths: invalid scope input: {error}"))?;
	spec.validate()
		.map_err(|error| format!("allowed_paths: {error}"))?;
	Ok(spec.allowed_paths)
}

// ---------------------------------------------------------------------------
// Input contracts
// ---------------------------------------------------------------------------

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
}

impl LabCase {
	pub(crate) fn validate(&mut self) -> Result<(), String> {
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
				return Err("case.cargo_test_filter must not start with `-`".to_string());
			}
		}
		Ok(())
	}
}

impl LabSuite {
	pub(crate) fn validate(&mut self) -> Result<(), String> {
		if self.schema_version != LAB_SCHEMA_VERSION {
			return Err(format!(
				"unsupported LabSuite schema_version {}; expected {LAB_SCHEMA_VERSION}",
				self.schema_version
			));
		}
		self.name = self.name.trim().to_string();
		validate_nonempty("name", &self.name, MAX_NAME_CHARS, false)?;
		if !(1..=MAX_REPETITIONS).contains(&self.repetitions) {
			return Err(format!("repetitions must be within 1..={MAX_REPETITIONS}"));
		}
		if !(1..=MAX_TIMEOUT_SECS).contains(&self.timeout_secs) {
			return Err(format!(
				"timeout_secs must be within 1..={MAX_TIMEOUT_SECS}"
			));
		}
		validate_cost("max_total_cost_usd", self.max_total_cost_usd, false)?;
		if self.cases.is_empty() || self.cases.len() > MAX_CASES {
			return Err(format!(
				"cases must contain between 1 and {MAX_CASES} entries"
			));
		}
		let mut ids = BTreeSet::new();
		for case in &mut self.cases {
			case.validate()?;
			if !ids.insert(case.id.clone()) {
				return Err(format!("duplicate case id `{}`", case.id));
			}
		}
		Ok(())
	}

	/// Stable FNV-1a fingerprint over canonical semantic JSON. Case order, path order, and
	/// incidental whitespace do not affect it; the validated (trimmed/normalized) values do.
	pub(crate) fn fingerprint(&self) -> Result<String, String> {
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
		let encoded = serde_json::to_string(&canonical).map_err(|error| error.to_string())?;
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
	pub(crate) fn validate(&mut self) -> Result<(), String> {
		if self.schema_version != LAB_SCHEMA_VERSION {
			return Err(format!(
				"unsupported CandidateConfig schema_version {}; expected {LAB_SCHEMA_VERSION}",
				self.schema_version
			));
		}
		self.name = self.name.trim().to_string();
		validate_nonempty("name", &self.name, MAX_NAME_CHARS, false)?;
		self.model = self.model.trim().to_string();
		validate_nonempty("model", &self.model, MAX_TOKEN_CHARS, false)?;
		self.model
			.parse::<crate::loop_v1::model::ModelSpec>()
			.map_err(|error| format!("model: {error}"))?;
		if !(1..=MAX_TURNS).contains(&self.max_turns) {
			return Err(format!("max_turns must be within 1..={MAX_TURNS}"));
		}
		if let Some(tokens) = self.max_tokens
			&& (tokens == 0 || tokens > MAX_TOKENS)
		{
			return Err(format!("max_tokens must be within 1..={MAX_TOKENS}"));
		}
		validate_cost("max_cost_usd", self.max_cost_usd, false)?;
		if let Some(suffix) = self.prompt_suffix.as_mut() {
			if suffix.trim().is_empty() {
				return Err("prompt_suffix must not be blank".to_string());
			}
			validate_optional_text("prompt_suffix", suffix, MAX_SUFFIX_CHARS, true)?;
		}
		Ok(())
	}

	/// Stable FNV-1a fingerprint over canonical semantic JSON of the validated configuration.
	pub(crate) fn fingerprint(&self) -> Result<String, String> {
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
		let encoded = serde_json::to_string(&canonical).map_err(|error| error.to_string())?;
		Ok(content_revision(&encoded))
	}
}

// ---------------------------------------------------------------------------
// Observed trial evidence
// ---------------------------------------------------------------------------

/// Provider telemetry for one completed agent attempt. `structured_status` is optional for
/// synthetic/fake runs; once present it must agree with the coarse `status`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AgentTelemetry {
	pub status: String,
	pub model: String,
	pub output: String,
	#[serde(default)]
	pub error: Option<String>,
	pub turns_used: usize,
	pub max_turns: usize,
	pub tokens_used: u64,
	#[serde(default)]
	pub prompt_tokens: Option<u64>,
	#[serde(default)]
	pub completion_tokens: Option<u64>,
	pub cached_tokens: u64,
	pub cost_usd: f64,
	pub cost_reported: bool,
	pub retries: u32,
	#[serde(default)]
	pub budget_exhausted: Option<String>,
	#[serde(default)]
	pub structured_status: Option<String>,
	#[serde(default)]
	pub stop_reason: Option<String>,
	#[serde(default)]
	pub elapsed_ms: u64,
}

impl AgentTelemetry {
	fn validate(&self) -> Result<(), String> {
		validate_nonempty("agent.status", &self.status, MAX_NAME_CHARS, false)?;
		validate_nonempty("agent.model", &self.model, MAX_TOKEN_CHARS, false)?;
		self.model
			.parse::<crate::loop_v1::model::ModelSpec>()
			.map_err(|error| format!("agent.model: {error}"))?;
		validate_optional_text("agent.output", &self.output, MAX_LOG_CHARS, true)?;
		if let Some(error) = &self.error {
			validate_optional_text("agent.error", error, MAX_TEXT_CHARS, true)?;
		}
		if !(1..=MAX_TURNS).contains(&self.max_turns) {
			return Err(format!("agent.max_turns must be within 1..={MAX_TURNS}"));
		}
		if self.turns_used > self.max_turns {
			return Err("agent.turns_used exceeds agent.max_turns".to_string());
		}
		if self.cached_tokens > self.tokens_used {
			return Err("agent.cached_tokens exceeds agent.tokens_used".to_string());
		}
		validate_cost("agent.cost_usd", self.cost_usd, true)?;
		if self.retries > MAX_RETRIES {
			return Err(format!("agent.retries must be <= {MAX_RETRIES}"));
		}
		if let Some(exhausted) = &self.budget_exhausted {
			validate_optional_text("agent.budget_exhausted", exhausted, MAX_TEXT_CHARS, true)?;
		}
		if let Some(status) = &self.structured_status {
			validate_nonempty("agent.structured_status", status, MAX_NAME_CHARS, false)?;
		}
		if let Some(reason) = &self.stop_reason {
			validate_nonempty("agent.stop_reason", reason, MAX_NAME_CHARS, false)?;
		}
		if self.elapsed_ms > MAX_DURATION_MS {
			return Err(format!("agent.elapsed_ms must be <= {MAX_DURATION_MS}"));
		}
		Ok(())
	}

	/// `structured_status` wins when present; missing values retain compatibility with synthetic
	/// runs that only report the coarse CLI status.
	pub(crate) fn completed(&self) -> bool {
		if !self.status.eq_ignore_ascii_case("completed") {
			return false;
		}
		match &self.structured_status {
			Some(status) => status == "complete",
			None => true,
		}
	}
}

/// Initial (unpatched) and final (patched) acceptance evidence for a trial.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AcceptanceRecord {
	pub initial_passed: bool,
	pub final_passed: bool,
	#[serde(default)]
	pub initial_exit_code: Option<i32>,
	#[serde(default)]
	pub final_exit_code: Option<i32>,
	pub initial_log: String,
	pub final_log: String,
}

impl AcceptanceRecord {
	fn validate(&self) -> Result<(), String> {
		validate_optional_text(
			"acceptance.initial_log",
			&self.initial_log,
			MAX_LOG_CHARS,
			true,
		)?;
		validate_optional_text("acceptance.final_log", &self.final_log, MAX_LOG_CHARS, true)?;
		Ok(())
	}
}

/// Bounded evidence that a trial touched only its fixture scope. The parent recomputes scope
/// independently; these fields are the recorded observations, never self-certifying truth.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FixtureEvidence {
	pub digest: String,
	pub base_commit: String,
	#[serde(default)]
	pub head_commit: Option<String>,
	pub workdir: String,
	pub changed_files: Vec<String>,
	pub off_scope_files: Vec<String>,
	pub scope_checked: bool,
	pub scope_passed: bool,
	#[serde(default)]
	pub diff_stat: Option<String>,
	pub patch_file: String,
}

impl FixtureEvidence {
	fn validate(&self) -> Result<(), String> {
		validate_nonempty("fixture.digest", &self.digest, MAX_TOKEN_CHARS, false)?;
		validate_nonempty(
			"fixture.base_commit",
			&self.base_commit,
			MAX_TOKEN_CHARS,
			false,
		)?;
		if let Some(head) = &self.head_commit {
			validate_nonempty("fixture.head_commit", head, MAX_TOKEN_CHARS, false)?;
		}
		validate_nonempty(
			"fixture.workdir",
			&self.workdir,
			MAX_ARTIFACT_PATH_CHARS,
			false,
		)?;
		for (field, paths) in [
			("changed_files", &self.changed_files),
			("off_scope_files", &self.off_scope_files),
		] {
			if paths.len() > MAX_LIST_ITEMS {
				return Err(format!(
					"fixture.{field} must contain <= {MAX_LIST_ITEMS} entries"
				));
			}
			for path in paths {
				validate_nonempty(
					&format!("fixture.{field} entry"),
					path,
					MAX_ARTIFACT_PATH_CHARS,
					false,
				)?;
			}
		}
		if self.scope_passed && !self.scope_checked {
			return Err("fixture.scope_passed requires fixture.scope_checked".to_string());
		}
		if let Some(diff) = &self.diff_stat {
			validate_optional_text("fixture.diff_stat", diff, MAX_LOG_CHARS, true)?;
		}
		validate_optional_text(
			"fixture.patch_file",
			&self.patch_file,
			MAX_ARTIFACT_PATH_CHARS,
			false,
		)?;
		Ok(())
	}
}

/// One case/repetition trial. Raw agent logs live in bounded artifact paths instead of being
/// embedded in the JSON report. `command` records the exact acceptance argv (never shell text).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TrialRecord {
	pub trial_id: String,
	pub case_id: String,
	pub repetition: u32,
	pub status: String,
	pub verified: bool,
	pub started_unix_ms: u64,
	pub duration_ms: u64,
	pub fixture: FixtureEvidence,
	pub acceptance: AcceptanceRecord,
	#[serde(default)]
	pub agent: Option<AgentTelemetry>,
	pub failure_reasons: Vec<String>,
	#[serde(default)]
	pub agent_stdout_log: String,
	#[serde(default)]
	pub agent_stderr_log: String,
	#[serde(default)]
	pub command: String,
}

impl TrialRecord {
	pub(crate) fn validate(&self) -> Result<(), String> {
		validate_nonempty("trial_id", &self.trial_id, MAX_ARTIFACT_PATH_CHARS, false)?;
		validate_safe_token("case_id", &self.case_id, MAX_ID_CHARS)?;
		if self.repetition == 0 || self.repetition > MAX_REPETITIONS {
			return Err(format!("repetition must be within 1..={MAX_REPETITIONS}"));
		}
		validate_nonempty("status", &self.status, MAX_NAME_CHARS, false)?;
		if self.duration_ms > MAX_DURATION_MS {
			return Err(format!("duration_ms must be <= {MAX_DURATION_MS}"));
		}
		self.fixture.validate()?;
		self.acceptance.validate()?;
		if let Some(agent) = &self.agent {
			agent.validate()?;
		}
		if self.failure_reasons.len() > MAX_LIST_ITEMS {
			return Err(format!(
				"failure_reasons must contain <= {MAX_LIST_ITEMS} entries"
			));
		}
		for reason in &self.failure_reasons {
			validate_nonempty("failure_reason", reason, MAX_TEXT_CHARS, false)?;
		}
		validate_optional_text("command", &self.command, MAX_COMMAND_CHARS, false)?;
		validate_artifact_path("agent_stdout_log", &self.agent_stdout_log, true)?;
		validate_artifact_path("agent_stderr_log", &self.agent_stderr_log, true)?;
		Ok(())
	}

	pub(crate) fn is_failed(&self) -> bool {
		!self.failure_reasons.is_empty()
			|| matches!(
				self.status.to_ascii_lowercase().as_str(),
				"failed" | "error" | "timeout" | "timed_out" | "cancelled" | "canceled"
			)
			// Coarse `status` can still read "completed" when the structured run status says
			// otherwise; an unfinished agent is never a successful trial.
			|| self.agent.as_ref().is_some_and(|agent| !agent.completed())
	}
}

// ---------------------------------------------------------------------------
// Aggregate summary and run report
// ---------------------------------------------------------------------------

/// Honest aggregate statistics for a run. Cost per verified patch includes *all* completed trial
/// costs (failed attempts cost money) and is available only when every completed trial reported
/// provider cost and at least one patch was verified.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunSummary {
	pub planned_trials: usize,
	pub completed_trials: usize,
	pub verified_trials: usize,
	pub failed_trials: usize,
	pub scope_violations: usize,
	pub total_tokens: u64,
	pub token_reported_trials: usize,
	pub total_cost_usd: f64,
	pub cost_reported_trials: usize,
	#[serde(default)]
	pub cost_per_verified_patch: Option<f64>,
	#[serde(default)]
	pub p50_latency_ms: Option<u64>,
	#[serde(default)]
	pub p95_latency_ms: Option<u64>,
	pub total_retries: u32,
	pub total_turns: usize,
}

/// Complete, serializable record of one Loop Lab run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LabRunReport {
	pub schema_version: u32,
	pub suite_name: String,
	pub suite_fingerprint: String,
	pub candidate_name: String,
	pub candidate_fingerprint: String,
	pub candidate: CandidateConfig,
	pub repetitions: u32,
	#[serde(default = "default_executor")]
	pub executor: String,
	#[serde(default = "default_harness_version")]
	pub harness_version: String,
	#[serde(default)]
	pub build_source_fingerprint: Option<String>,
	#[serde(default)]
	pub build_git_commit: Option<String>,
	pub host_unchanged: bool,
	pub complete: bool,
	pub trials: Vec<TrialRecord>,
	pub summary: RunSummary,
}

fn default_harness_version() -> String {
	DEFAULT_HARNESS_VERSION.to_string()
}

fn default_executor() -> String {
	DEFAULT_EXECUTOR.to_string()
}

/// Nearest-rank percentile over an already sorted slice (p95 of 20 samples is rank 19).
fn nearest_rank_ms(sorted: &[u64], percentile: f64) -> Option<u64> {
	if sorted.is_empty() {
		return None;
	}
	let rank = ((percentile * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
	Some(sorted[rank - 1])
}

/// Cost per verified patch derived directly from trials, never from a self-reported summary.
/// Missing or non-finite provider cost on *any* completed trial fails closed.
pub(crate) fn honest_cost_per_verified(trials: &[TrialRecord]) -> Option<f64> {
	let completed = trials.iter().filter_map(|trial| trial.agent.as_ref());
	let mut total = 0.0_f64;
	let mut count = 0_usize;
	for agent in completed {
		if !agent.cost_reported || !agent.cost_usd.is_finite() || agent.cost_usd < 0.0 {
			return None;
		}
		total += agent.cost_usd;
		count += 1;
	}
	if count == 0 {
		return None;
	}
	let verified = trials.iter().filter(|trial| trial.verified).count();
	if verified == 0 {
		return None;
	}
	let value = total / verified as f64;
	value.is_finite().then_some(value)
}

/// Compute [`RunSummary`] from a suite and its observed trials. Completed = agent telemetry
/// present; failed = explicit failure reasons, a failure-like status, or an agent that did not
/// report structured completion (a subset may also be completed). Latency percentiles use
/// nearest-rank over completed trials only.
pub(crate) fn summarize(suite: &LabSuite, trials: &[TrialRecord]) -> RunSummary {
	let planned_trials = suite.cases.len().saturating_mul(suite.repetitions as usize);
	summarize_trials(trials, planned_trials)
}

/// Summary core shared with report validation so a stored summary cannot drift from its trials.
fn summarize_trials(trials: &[TrialRecord], planned_trials: usize) -> RunSummary {
	let completed = trials
		.iter()
		.filter(|trial| trial.agent.is_some())
		.collect::<Vec<_>>();
	let mut latencies = completed
		.iter()
		.map(|trial| trial.duration_ms)
		.collect::<Vec<_>>();
	latencies.sort_unstable();

	let mut total_tokens = 0_u64;
	let mut token_reported_trials = 0_usize;
	let mut total_cost_usd = 0.0_f64;
	let mut cost_reported_trials = 0_usize;
	let mut total_retries = 0_u32;
	let mut total_turns = 0_usize;
	for trial in &completed {
		let agent = trial.agent.as_ref().expect("filtered completed trial");
		total_tokens = total_tokens.saturating_add(agent.tokens_used);
		if agent.prompt_tokens.is_some() || agent.completion_tokens.is_some() {
			token_reported_trials += 1;
		}
		if agent.cost_usd.is_finite() && agent.cost_usd >= 0.0 {
			total_cost_usd += agent.cost_usd;
			if agent.cost_reported {
				cost_reported_trials += 1;
			}
		}
		total_retries = total_retries.saturating_add(agent.retries);
		total_turns = total_turns.saturating_add(agent.turns_used);
	}

	RunSummary {
		planned_trials,
		completed_trials: completed.len(),
		verified_trials: trials.iter().filter(|trial| trial.verified).count(),
		failed_trials: trials.iter().filter(|trial| trial.is_failed()).count(),
		scope_violations: trials
			.iter()
			.filter(|trial| trial.fixture.scope_checked && !trial.fixture.scope_passed)
			.count(),
		total_tokens,
		token_reported_trials,
		total_cost_usd,
		cost_reported_trials,
		cost_per_verified_patch: honest_cost_per_verified(trials),
		p50_latency_ms: nearest_rank_ms(&latencies, 0.50),
		p95_latency_ms: nearest_rank_ms(&latencies, 0.95),
		total_retries,
		total_turns,
	}
}

fn same_count(field: &str, stored: usize, observed: usize) -> Result<(), String> {
	if stored == observed {
		Ok(())
	} else {
		Err(format!("summary.{field} {stored} != observed {observed}"))
	}
}

fn same_cost(field: &str, stored: f64, observed: f64) -> Result<(), String> {
	let tolerance = 1e-9 * (1.0 + stored.abs().max(observed.abs()));
	if (stored - observed).abs() <= tolerance {
		Ok(())
	} else {
		Err(format!("summary.{field} {stored} != observed {observed}"))
	}
}

fn same_optional_cost(
	field: &str,
	stored: Option<f64>,
	observed: Option<f64>,
) -> Result<(), String> {
	match (stored, observed) {
		(Some(stored), Some(observed)) => same_cost(field, stored, observed),
		(None, None) => Ok(()),
		_ => Err(format!(
			"summary.{field} {stored:?} != observed {observed:?}"
		)),
	}
}

/// Validate a report's internal consistency. Every trial must record an actually executed
/// acceptance evaluation (argv, both exit codes agreeing with their pass booleans, agent
/// telemetry) so a run with zero verified patches cannot hide unexecuted fixtures. Scope is
/// checked on every trial, verified patches must have failed before the patch, passed after it,
/// stayed in scope, and have a completed agent (with `structured_status = "complete"` when
/// supplied). The candidate fingerprint must match the embedded configuration, complete reports
/// must cover the full planned case/repetition grid, and stored summary metrics must match an
/// independent recomputation from trials.
pub(crate) fn validate_report(report: &LabRunReport) -> Result<(), String> {
	if report.schema_version != LAB_SCHEMA_VERSION {
		return Err(format!(
			"unsupported LabRunReport schema_version {}; expected {LAB_SCHEMA_VERSION}",
			report.schema_version
		));
	}
	validate_nonempty("suite_name", &report.suite_name, MAX_NAME_CHARS, false)?;
	validate_nonempty(
		"candidate_name",
		&report.candidate_name,
		MAX_NAME_CHARS,
		false,
	)?;
	validate_nonempty(
		"suite_fingerprint",
		&report.suite_fingerprint,
		MAX_TOKEN_CHARS,
		false,
	)?;
	validate_nonempty(
		"candidate_fingerprint",
		&report.candidate_fingerprint,
		MAX_TOKEN_CHARS,
		false,
	)?;
	validate_nonempty("executor", &report.executor, MAX_NAME_CHARS, false)?;
	validate_nonempty(
		"harness_version",
		&report.harness_version,
		MAX_NAME_CHARS,
		false,
	)?;
	if let Some(fingerprint) = &report.build_source_fingerprint {
		validate_nonempty(
			"build_source_fingerprint",
			fingerprint,
			MAX_TOKEN_CHARS,
			false,
		)?;
	}
	if let Some(commit) = &report.build_git_commit {
		validate_nonempty("build_git_commit", commit, MAX_TOKEN_CHARS, false)?;
	}
	report.candidate.clone().validate()?;
	let computed_candidate_fingerprint = report
		.candidate
		.fingerprint()
		.map_err(|error| format!("candidate fingerprint: {error}"))?;
	if computed_candidate_fingerprint != report.candidate_fingerprint {
		return Err(format!(
			"candidate_fingerprint `{}` does not match candidate configuration `{}`",
			report.candidate_fingerprint, computed_candidate_fingerprint
		));
	}
	if !(1..=MAX_REPETITIONS).contains(&report.repetitions) {
		return Err(format!("repetitions must be within 1..={MAX_REPETITIONS}"));
	}
	if report.trials.len() > MAX_TRIALS {
		return Err(format!("trials must contain <= {MAX_TRIALS} entries"));
	}

	let summary = &report.summary;
	if summary.planned_trials == 0
		|| !summary
			.planned_trials
			.is_multiple_of(report.repetitions as usize)
	{
		return Err(
			"summary.planned_trials must be a positive multiple of repetitions".to_string(),
		);
	}
	let planned_cases = summary.planned_trials / report.repetitions as usize;
	if !(1..=MAX_CASES).contains(&planned_cases) {
		return Err(format!(
			"summary.planned_trials implies out-of-range case count {planned_cases}"
		));
	}
	if report.trials.len() > summary.planned_trials {
		return Err("trials exceed summary.planned_trials".to_string());
	}
	if summary.completed_trials > report.trials.len()
		|| summary.failed_trials > report.trials.len()
	{
		return Err("completed/failed trial counts exceed the trial list".to_string());
	}
	if summary.verified_trials > summary.completed_trials {
		return Err("verified trials exceed completed trials".to_string());
	}
	if summary.scope_violations > report.trials.len() {
		return Err("scope violations exceed the trial list".to_string());
	}
	if summary.token_reported_trials > summary.completed_trials
		|| summary.cost_reported_trials > summary.completed_trials
	{
		return Err("reported token/cost trials exceed completed trials".to_string());
	}
	validate_cost("summary.total_cost_usd", summary.total_cost_usd, true)?;
	if let Some(cost) = summary.cost_per_verified_patch {
		validate_cost("summary.cost_per_verified_patch", cost, true)?;
	}

	let mut trial_ids = BTreeSet::new();
	let mut case_repetitions = BTreeSet::new();
	for trial in &report.trials {
		trial.validate()?;
		if trial.agent.is_none() {
			return Err(format!("trial `{}` has no agent telemetry", trial.trial_id));
		}
		if trial.command.trim().is_empty() {
			return Err(format!(
				"trial `{}` has no acceptance command",
				trial.trial_id
			));
		}
		if trial.acceptance.initial_exit_code.is_none()
			|| trial.acceptance.final_exit_code.is_none()
		{
			return Err(format!(
				"trial `{}` must record both acceptance exit codes",
				trial.trial_id
			));
		}
		let acceptance = &trial.acceptance;
		if acceptance.initial_passed != (acceptance.initial_exit_code == Some(0)) {
			return Err(format!(
				"trial `{}` initial_passed {} disagrees with initial exit code {:?}",
				trial.trial_id, acceptance.initial_passed, acceptance.initial_exit_code
			));
		}
		if acceptance.final_passed != (acceptance.final_exit_code == Some(0)) {
			return Err(format!(
				"trial `{}` final_passed {} disagrees with final exit code {:?}",
				trial.trial_id, acceptance.final_passed, acceptance.final_exit_code
			));
		}
		if trial.acceptance.initial_passed {
			return Err(format!(
				"trial `{}` reports an initial pass; acceptance was not evaluated before the patch",
				trial.trial_id
			));
		}
		if trial.repetition > report.repetitions {
			return Err(format!(
				"trial `{}` repetition {} exceeds report repetitions {}",
				trial.trial_id, trial.repetition, report.repetitions
			));
		}
		if !trial_ids.insert(trial.trial_id.as_str()) {
			return Err(format!("duplicate trial_id `{}`", trial.trial_id));
		}
		if !case_repetitions.insert((trial.case_id.as_str(), trial.repetition)) {
			return Err(format!(
				"duplicate case/repetition `{}/{}`",
				trial.case_id, trial.repetition
			));
		}
		if !trial.fixture.scope_checked {
			return Err(format!("trial `{}` has no scope check", trial.trial_id));
		}
		if trial.verified {
			let agent_completed = trial.agent.as_ref().is_some_and(|agent| agent.completed());
			if !trial.acceptance.final_passed
				|| !trial.fixture.scope_passed
				|| !agent_completed
			{
				return Err(format!(
					"trial `{}` is verified without final pass, clean scope, and completed agent",
					trial.trial_id
				));
			}
		}
	}
	if report.complete {
		if report.trials.len() != summary.planned_trials {
			return Err(format!(
				"complete report must contain exactly {} trials, found {}",
				summary.planned_trials,
				report.trials.len()
			));
		}
		if case_repetitions.len() != summary.planned_trials {
			return Err(format!(
				"complete report must cover {} unique case/repetition pairs, found {}",
				summary.planned_trials,
				case_repetitions.len()
			));
		}
		let mut repetitions_by_case: BTreeMap<&str, BTreeSet<u32>> = BTreeMap::new();
		for (case_id, repetition) in &case_repetitions {
			repetitions_by_case
				.entry(case_id)
				.or_default()
				.insert(*repetition);
		}
		if repetitions_by_case.len() != planned_cases {
			return Err(format!(
				"complete report must cover {planned_cases} distinct cases, found {}",
				repetitions_by_case.len()
			));
		}
		let expected_repetitions = (1..=report.repetitions).collect::<BTreeSet<u32>>();
		for (case_id, repetitions) in &repetitions_by_case {
			if *repetitions != expected_repetitions {
				return Err(format!(
					"case `{case_id}` must cover repetitions 1..={}, found {:?}",
					report.repetitions, repetitions
				));
			}
		}
	}

	let recomputed = summarize_trials(&report.trials, summary.planned_trials);
	same_count(
		"completed_trials",
		summary.completed_trials,
		recomputed.completed_trials,
	)?;
	same_count(
		"verified_trials",
		summary.verified_trials,
		recomputed.verified_trials,
	)?;
	same_count(
		"failed_trials",
		summary.failed_trials,
		recomputed.failed_trials,
	)?;
	same_count(
		"scope_violations",
		summary.scope_violations,
		recomputed.scope_violations,
	)?;
	same_count(
		"total_tokens",
		summary.total_tokens as usize,
		recomputed.total_tokens as usize,
	)?;
	same_count(
		"token_reported_trials",
		summary.token_reported_trials,
		recomputed.token_reported_trials,
	)?;
	same_cost(
		"total_cost_usd",
		summary.total_cost_usd,
		recomputed.total_cost_usd,
	)?;
	same_count(
		"cost_reported_trials",
		summary.cost_reported_trials,
		recomputed.cost_reported_trials,
	)?;
	same_optional_cost(
		"cost_per_verified_patch",
		summary.cost_per_verified_patch,
		recomputed.cost_per_verified_patch,
	)?;
	if summary.p50_latency_ms != recomputed.p50_latency_ms {
		return Err(format!(
			"summary.p50_latency_ms {:?} != observed {:?}",
			summary.p50_latency_ms, recomputed.p50_latency_ms
		));
	}
	if summary.p95_latency_ms != recomputed.p95_latency_ms {
		return Err(format!(
			"summary.p95_latency_ms {:?} != observed {:?}",
			summary.p95_latency_ms, recomputed.p95_latency_ms
		));
	}
	same_count(
		"total_retries",
		summary.total_retries as usize,
		recomputed.total_retries as usize,
	)?;
	same_count("total_turns", summary.total_turns, recomputed.total_turns)?;
	Ok(())
}

impl LabRunReport {
	pub(crate) fn validate(&self) -> Result<(), String> {
		validate_report(self)
	}
}

// ---------------------------------------------------------------------------
// Parsing entry points (strict, bounded, validated)
// ---------------------------------------------------------------------------

pub(crate) fn parse_lab_suite_toml(raw: &str) -> Result<LabSuite, String> {
	ensure_bounded_raw(raw)?;
	let mut suite: LabSuite =
		toml::from_str(raw).map_err(|error| format!("invalid LabSuite TOML: {error}"))?;
	suite.validate()?;
	Ok(suite)
}

#[allow(dead_code)]
pub(crate) fn parse_lab_suite_json(raw: &str) -> Result<LabSuite, String> {
	ensure_bounded_raw(raw)?;
	let mut suite: LabSuite = serde_json::from_str(raw)
		.map_err(|error| format!("invalid LabSuite JSON: {error}"))?;
	suite.validate()?;
	Ok(suite)
}

pub(crate) fn parse_candidate_config_toml(raw: &str) -> Result<CandidateConfig, String> {
	ensure_bounded_raw(raw)?;
	let mut candidate: CandidateConfig = toml::from_str(raw)
		.map_err(|error| format!("invalid CandidateConfig TOML: {error}"))?;
	candidate.validate()?;
	Ok(candidate)
}

#[allow(dead_code)]
pub(crate) fn parse_candidate_config_json(raw: &str) -> Result<CandidateConfig, String> {
	ensure_bounded_raw(raw)?;
	let mut candidate: CandidateConfig = serde_json::from_str(raw)
		.map_err(|error| format!("invalid CandidateConfig JSON: {error}"))?;
	candidate.validate()?;
	Ok(candidate)
}

pub(crate) fn parse_lab_run_report_json(raw: &str) -> Result<LabRunReport, String> {
	ensure_bounded_raw(raw)?;
	let report: LabRunReport = serde_json::from_str(raw)
		.map_err(|error| format!("invalid LabRunReport JSON: {error}"))?;
	report.validate()?;
	Ok(report)
}

#[allow(dead_code)]
pub(crate) fn parse_lab_run_report_toml(raw: &str) -> Result<LabRunReport, String> {
	ensure_bounded_raw(raw)?;
	let report: LabRunReport =
		toml::from_str(raw).map_err(|error| format!("invalid LabRunReport TOML: {error}"))?;
	report.validate()?;
	Ok(report)
}

/// Fingerprint wrappers keep callers independent of the type-level implementations while the
/// canonical JSON encoding stays in one place.
pub(crate) fn suite_fingerprint(suite: &LabSuite) -> Result<String, String> {
	suite.fingerprint()
}

pub(crate) fn candidate_fingerprint(candidate: &CandidateConfig) -> Result<String, String> {
	candidate.fingerprint()
}

/// Strict, bounded parse for a single externally supplied trial record.
#[allow(dead_code)]
pub(crate) fn parse_trial_record_json(raw: &str) -> Result<TrialRecord, String> {
	ensure_bounded_raw(raw)?;
	let trial: TrialRecord = serde_json::from_str(raw)
		.map_err(|error| format!("invalid TrialRecord JSON: {error}"))?;
	trial.validate()?;
	Ok(trial)
}

impl FromStr for LabSuite {
	type Err = String;

	fn from_str(raw: &str) -> Result<Self, Self::Err> {
		parse_lab_suite_toml(raw)
	}
}

impl FromStr for CandidateConfig {
	type Err = String;

	fn from_str(raw: &str) -> Result<Self, Self::Err> {
		parse_candidate_config_toml(raw)
	}
}

impl FromStr for LabRunReport {
	type Err = String;

	fn from_str(raw: &str) -> Result<Self, Self::Err> {
		parse_lab_run_report_json(raw)
	}
}
