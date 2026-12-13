//! Observed trial evidence: agent telemetry, acceptance records, fixture scope, and trials.

use serde::{Deserialize, Serialize};

use super::validate::{
	bounded_text, validate_artifact_path, validate_cost, validate_nonempty,
	validate_optional_text, validate_safe_token,
};
use super::{
	MAX_ARTIFACT_PATH_CHARS, MAX_COMMAND_CHARS, MAX_DURATION_MS, MAX_ID_CHARS, MAX_LIST_ITEMS,
	MAX_LOG_CHARS, MAX_NAME_CHARS, MAX_REPETITIONS, MAX_RETRIES, MAX_TEXT_CHARS,
	MAX_TOKEN_CHARS, MAX_TURNS,
};
use refinery_base::Error;
use refinery_base::error::Context as _;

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
	/// Clamp every string to what [`Self::validate`] accepts. The lab agent bounds its own
	/// strings, but a report must not be lost to one that did not: evidence is truncated,
	/// never fatal.
	pub(crate) fn bounded(mut self) -> Self {
		self.status = bounded_text(&self.status, MAX_NAME_CHARS, false);
		self.model = bounded_text(&self.model, MAX_TOKEN_CHARS, false);
		self.output = bounded_text(&self.output, MAX_LOG_CHARS, true);
		self.error = self
			.error
			.map(|error| bounded_text(&error, MAX_TEXT_CHARS, true));
		self.budget_exhausted = self
			.budget_exhausted
			.map(|exhausted| bounded_text(&exhausted, MAX_TEXT_CHARS, true));
		self.structured_status = self
			.structured_status
			.map(|status| bounded_text(&status, MAX_NAME_CHARS, false));
		self.stop_reason = self
			.stop_reason
			.map(|reason| bounded_text(&reason, MAX_NAME_CHARS, false));
		self
	}

	fn validate(&self) -> Result<(), Error> {
		validate_nonempty("agent.status", &self.status, MAX_NAME_CHARS, false)?;
		validate_nonempty("agent.model", &self.model, MAX_TOKEN_CHARS, false)?;
		self.model
			.parse::<refinery_base::ModelSpec>()
			.context("agent.model")?;
		validate_optional_text("agent.output", &self.output, MAX_LOG_CHARS, true)?;
		if let Some(error) = &self.error {
			validate_optional_text("agent.error", error, MAX_TEXT_CHARS, true)?;
		}
		if !(1..=MAX_TURNS).contains(&self.max_turns) {
			return Err(format!("agent.max_turns must be within 1..={MAX_TURNS}").into());
		}
		if self.turns_used > self.max_turns {
			return Err("agent.turns_used exceeds agent.max_turns".into());
		}
		if self.cached_tokens > self.tokens_used {
			return Err("agent.cached_tokens exceeds agent.tokens_used".into());
		}
		validate_cost("agent.cost_usd", self.cost_usd, true)?;
		if self.retries > MAX_RETRIES {
			return Err(format!("agent.retries must be <= {MAX_RETRIES}").into());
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
			return Err(format!("agent.elapsed_ms must be <= {MAX_DURATION_MS}").into());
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

/// Initial (unpatched) and final (patched) acceptance evidence for a trial, for the test the
/// agent was shown and for the one it was not.
///
/// The held-out fields default so a version 1 report still parses and is then refused by its
/// schema version, with a sentence that says why, instead of failing on a missing key.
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
	#[serde(default)]
	pub held_out_initial_passed: bool,
	#[serde(default)]
	pub held_out_initial_exit_code: Option<i32>,
	#[serde(default)]
	pub held_out_initial_log: String,
	#[serde(default)]
	pub held_out_passed: bool,
	#[serde(default)]
	pub held_out_exit_code: Option<i32>,
	#[serde(default)]
	pub held_out_log: String,
	#[serde(default)]
	pub held_out_command: String,
}

impl AcceptanceRecord {
	fn validate(&self) -> Result<(), Error> {
		validate_optional_text(
			"acceptance.initial_log",
			&self.initial_log,
			MAX_LOG_CHARS,
			true,
		)?;
		validate_optional_text("acceptance.final_log", &self.final_log, MAX_LOG_CHARS, true)?;
		validate_optional_text(
			"acceptance.held_out_initial_log",
			&self.held_out_initial_log,
			MAX_LOG_CHARS,
			true,
		)?;
		validate_optional_text(
			"acceptance.held_out_log",
			&self.held_out_log,
			MAX_LOG_CHARS,
			true,
		)?;
		validate_optional_text(
			"acceptance.held_out_command",
			&self.held_out_command,
			MAX_COMMAND_CHARS,
			false,
		)?;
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
	fn validate(&self) -> Result<(), Error> {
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
				)
				.into());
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
			return Err("fixture.scope_passed requires fixture.scope_checked".into());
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
	pub(crate) fn validate(&self) -> Result<(), Error> {
		validate_nonempty("trial_id", &self.trial_id, MAX_ARTIFACT_PATH_CHARS, false)?;
		validate_safe_token("case_id", &self.case_id, MAX_ID_CHARS)?;
		if self.repetition == 0 || self.repetition > MAX_REPETITIONS {
			return Err(format!("repetition must be within 1..={MAX_REPETITIONS}").into());
		}
		validate_nonempty("status", &self.status, MAX_NAME_CHARS, false)?;
		if self.duration_ms > MAX_DURATION_MS {
			return Err(format!("duration_ms must be <= {MAX_DURATION_MS}").into());
		}
		self.fixture.validate()?;
		self.acceptance.validate()?;
		if let Some(agent) = &self.agent {
			agent.validate()?;
		}
		if self.failure_reasons.len() > MAX_LIST_ITEMS {
			return Err(
				format!("failure_reasons must contain <= {MAX_LIST_ITEMS} entries").into(),
			);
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
