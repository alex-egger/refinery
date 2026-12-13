//! Strict, bounded parsing and fingerprint entry points.

use std::str::FromStr;

use super::report::LabRunReport;
use super::suite::{CandidateConfig, LabSuite};
use super::validate::ensure_bounded_raw;
use refinery_base::Error;
use refinery_base::error::Context as _;

pub(crate) fn parse_lab_suite_toml(raw: &str) -> Result<LabSuite, Error> {
	ensure_bounded_raw(raw)?;
	let mut suite: LabSuite = toml::from_str(raw).context("invalid LabSuite TOML")?;
	suite.validate()?;
	Ok(suite)
}

pub(crate) fn parse_candidate_config_toml(raw: &str) -> Result<CandidateConfig, Error> {
	ensure_bounded_raw(raw)?;
	let mut candidate: CandidateConfig =
		toml::from_str(raw).context("invalid CandidateConfig TOML")?;
	candidate.validate()?;
	Ok(candidate)
}

pub(crate) fn parse_lab_run_report_json(raw: &str) -> Result<LabRunReport, Error> {
	ensure_bounded_raw(raw)?;
	let report: LabRunReport =
		serde_json::from_str(raw).context("invalid LabRunReport JSON")?;
	report.validate()?;
	Ok(report)
}

/// Fingerprint wrappers keep callers independent of the type-level implementations while the
/// canonical JSON encoding stays in one place.
pub(crate) fn suite_fingerprint(suite: &LabSuite) -> Result<String, Error> {
	suite.fingerprint()
}

pub(crate) fn candidate_fingerprint(candidate: &CandidateConfig) -> Result<String, Error> {
	candidate.fingerprint()
}

/// Strict, bounded parse for a single externally supplied trial record.
impl FromStr for LabSuite {
	type Err = Error;

	fn from_str(raw: &str) -> Result<Self, Self::Err> {
		parse_lab_suite_toml(raw)
	}
}

impl FromStr for CandidateConfig {
	type Err = Error;

	fn from_str(raw: &str) -> Result<Self, Self::Err> {
		parse_candidate_config_toml(raw)
	}
}

impl FromStr for LabRunReport {
	type Err = Error;

	fn from_str(raw: &str) -> Result<Self, Self::Err> {
		parse_lab_run_report_json(raw)
	}
}
