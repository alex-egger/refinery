//! Strict, bounded parsing and fingerprint entry points.

use std::str::FromStr;

use super::report::LabRunReport;
use super::suite::{CandidateConfig, LabSuite};
use super::validate::ensure_bounded_raw;

pub(crate) fn parse_lab_suite_toml(raw: &str) -> Result<LabSuite, String> {
	ensure_bounded_raw(raw)?;
	let mut suite: LabSuite =
		toml::from_str(raw).map_err(|error| format!("invalid LabSuite TOML: {error}"))?;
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

pub(crate) fn parse_lab_run_report_json(raw: &str) -> Result<LabRunReport, String> {
	ensure_bounded_raw(raw)?;
	let report: LabRunReport = serde_json::from_str(raw)
		.map_err(|error| format!("invalid LabRunReport JSON: {error}"))?;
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
