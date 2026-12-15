//! The durable Loop Lab ledger.
//!
//! A run's report lives under `target/`, which the next `cargo clean` takes with it, so nothing
//! about a past run survives to be compared against and every baseline has to be carried around
//! by hand. The ledger is the part that survives: an append-only JSON Lines file outside the
//! build tree, where a run is recorded once under a name and found again by that name.
//!
//! It is append-only on purpose. Re-pointing a baseline adds a line and the newest line for a
//! name wins, so what a name meant last month is still in the file to be read.

use std::{
	fs::{self, OpenOptions},
	io::Write,
	path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::model::{LAB_SCHEMA_VERSION, LabRunReport, validate_safe_token};
use refinery_base::Error;
use refinery_base::error::Context as _;

/// The most entries a read takes before it refuses the file.
const MAX_ENTRIES: usize = 512;
/// The most one entry's line may weigh.
const MAX_LINE_BYTES: usize = 8 * 1024;
/// The most a whole ledger file may weigh.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// The most characters in a baseline name.
const MAX_NAME_CHARS: usize = 64;

/// One recorded run: enough to find its report again and to say what it was without opening it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LedgerEntry {
	pub schema_version: u32,
	/// The name this run is found by.
	pub name: String,
	pub recorded_at: String,
	/// Where the report is. Absolute, so a name resolves from any working directory.
	pub report_path: String,
	pub suite_name: String,
	pub suite_fingerprint: String,
	pub candidate_name: String,
	pub candidate_fingerprint: String,
	pub repetitions: u32,
	pub trials: usize,
	pub verified_trials: usize,
	pub verified_rate: f64,
	pub total_cost_usd: f64,
	pub harness_version: String,
	pub build_source_fingerprint: Option<String>,
	pub build_git_commit: Option<String>,
}

impl LedgerEntry {
	fn validate(&self) -> Result<(), Error> {
		if self.schema_version != LAB_SCHEMA_VERSION {
			return Err(format!(
				"unsupported ledger schema_version {}; expected {LAB_SCHEMA_VERSION}",
				self.schema_version
			)
			.into());
		}
		validate_name(&self.name)?;
		if self.report_path.trim().is_empty() {
			return Err("report_path must not be empty".into());
		}
		if self.verified_trials > self.trials {
			return Err(format!(
				"verified_trials {} exceeds trials {}",
				self.verified_trials, self.trials
			)
			.into());
		}
		if !self.verified_rate.is_finite() || !(0.0..=1.0).contains(&self.verified_rate) {
			return Err("verified_rate must be finite and within 0..=1".into());
		}
		if !self.total_cost_usd.is_finite() || self.total_cost_usd < 0.0 {
			return Err("total_cost_usd must be finite and nonnegative".into());
		}
		Ok(())
	}
}

/// A baseline name is a safe token: it reaches a command line and a person's shell history.
fn validate_name(name: &str) -> Result<(), Error> {
	validate_safe_token("baseline name", name, MAX_NAME_CHARS)
}

/// Where the ledger lives when nothing says otherwise: beside the memory file, outside the
/// build tree, so `cargo clean` leaves it alone.
pub(crate) fn default_ledger_path() -> PathBuf {
	refinery_memory::memory_file()
		.parent()
		.map(|dir| dir.join("loop-lab"))
		.unwrap_or_else(|| std::env::temp_dir().join("refinery-loop-lab"))
		.join("ledger.jsonl")
}

/// The ledger's bytes, or `None` when there is no ledger yet. A ledger that exists must be a
/// regular file of a bounded size; a symlink is refused rather than followed.
fn read_bounded(path: &Path) -> Result<Option<String>, Error> {
	let metadata = match fs::symlink_metadata(path) {
		Ok(metadata) => metadata,
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
		Err(error) => return Err(format!("ledger {}: {error}", path.display()).into()),
	};
	if !metadata.is_file()
		|| metadata.file_type().is_symlink()
		|| metadata.len() > MAX_FILE_BYTES
	{
		return Err(format!(
			"ledger must be a regular non-symlink file <= {MAX_FILE_BYTES} bytes: {}",
			path.display()
		)
		.into());
	}
	fs::read_to_string(path)
		.map(Some)
		.context(format!("ledger {}", path.display()))
}

/// Every entry in the ledger, oldest first. A ledger that is not there yet is empty, not an
/// error: the first run to be recorded is not a failure.
pub(crate) fn entries(path: &Path) -> Result<Vec<LedgerEntry>, Error> {
	let Some(raw) = read_bounded(path)? else {
		return Ok(Vec::new());
	};
	let mut parsed = Vec::new();
	for (number, line) in raw.lines().enumerate() {
		let line = line.trim();
		if line.is_empty() {
			continue;
		}
		if line.len() > MAX_LINE_BYTES {
			return Err(
				format!("ledger line {} exceeds {MAX_LINE_BYTES} bytes", number + 1).into(),
			);
		}
		let entry: LedgerEntry =
			serde_json::from_str(line).context(format!("ledger line {}", number + 1))?;
		entry.validate()?;
		parsed.push(entry);
		if parsed.len() > MAX_ENTRIES {
			return Err(format!("ledger holds more than {MAX_ENTRIES} entries").into());
		}
	}
	Ok(parsed)
}

/// The newest entry recorded under `name`.
pub(crate) fn resolve(path: &Path, name: &str) -> Result<LedgerEntry, Error> {
	validate_name(name)?;
	entries(path)?
		.into_iter()
		.rev()
		.find(|entry| entry.name == name)
		.ok_or_else(|| format!("no baseline named `{name}` in {}", path.display()))
		.map_err(Error::from)
}

/// Append one entry. A name that is already taken is refused unless `replace` is asked for, so
/// a typo cannot silently re-point a baseline somebody else is comparing against.
pub(crate) fn record(path: &Path, entry: LedgerEntry, replace: bool) -> Result<(), Error> {
	entry.validate()?;
	if !replace && entries(path)?.iter().any(|other| other.name == entry.name) {
		return Err(format!(
			"baseline `{}` is already recorded; pass --replace to move it to this report",
			entry.name
		)
		.into());
	}
	if let Ok(metadata) = fs::symlink_metadata(path)
		&& (metadata.file_type().is_symlink() || !metadata.is_file())
	{
		return Err(format!(
			"ledger must be a regular non-symlink file: {}",
			path.display()
		)
		.into());
	}
	if let Some(parent) = path
		.parent()
		.filter(|parent| !parent.as_os_str().is_empty())
	{
		fs::create_dir_all(parent)
			.context(format!("ledger directory {}", parent.display()))?;
	}
	let mut line = serde_json::to_string(&entry)?;
	line.push('\n');
	OpenOptions::new()
		.create(true)
		.append(true)
		.open(path)
		.and_then(|mut file| file.write_all(line.as_bytes()))
		.context(format!("ledger {}", path.display()))
}

/// The entry a report is recorded as. `report_path` is the caller-resolved absolute path, so a
/// name resolves the same way from any working directory.
pub(crate) fn entry_from_report(
	report: &LabRunReport,
	name: &str,
	report_path: &str,
) -> Result<LedgerEntry, Error> {
	validate_name(name)?;
	let trials = report.trials.len();
	Ok(LedgerEntry {
		schema_version: LAB_SCHEMA_VERSION,
		name: name.to_string(),
		recorded_at: refinery_memory::now(),
		report_path: report_path.to_string(),
		suite_name: report.suite_name.clone(),
		suite_fingerprint: report.suite_fingerprint.clone(),
		candidate_name: report.candidate_name.clone(),
		candidate_fingerprint: report.candidate_fingerprint.clone(),
		repetitions: report.repetitions,
		trials,
		verified_trials: report.summary.verified_trials,
		verified_rate: if trials == 0 {
			0.0
		} else {
			report.summary.verified_trials as f64 / trials as f64
		},
		total_cost_usd: report.summary.total_cost_usd,
		harness_version: report.harness_version.clone(),
		build_source_fingerprint: report.build_source_fingerprint.clone(),
		build_git_commit: report.build_git_commit.clone(),
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn temp_ledger(tag: &str) -> PathBuf {
		std::env::temp_dir().join(format!(
			"loop-lab-ledger-{tag}-{}.jsonl",
			std::process::id()
		))
	}

	fn entry(name: &str, verified: usize) -> LedgerEntry {
		LedgerEntry {
			schema_version: LAB_SCHEMA_VERSION,
			name: name.to_string(),
			recorded_at: "2026-12-04T18:03:11Z".to_string(),
			report_path: "/runs/one/run.json".to_string(),
			suite_name: "suite".to_string(),
			suite_fingerprint: "fingerprint".to_string(),
			candidate_name: "candidate".to_string(),
			candidate_fingerprint: "candidate-fingerprint".to_string(),
			repetitions: 5,
			trials: 10,
			verified_trials: verified,
			verified_rate: verified as f64 / 10.0,
			total_cost_usd: 0.5,
			harness_version: "test".to_string(),
			build_source_fingerprint: None,
			build_git_commit: None,
		}
	}

	#[test]
	fn a_ledger_that_is_not_there_yet_is_empty() {
		let path = temp_ledger("missing");
		let _ = fs::remove_file(&path);
		assert!(
			entries(&path)
				.expect("no ledger is not an error")
				.is_empty()
		);
	}

	#[test]
	fn an_entry_is_written_and_found_by_name() {
		let path = temp_ledger("round-trip");
		let _ = fs::remove_file(&path);
		record(&path, entry("main", 7), false).expect("first record");
		let found = resolve(&path, "main").expect("the name resolves");
		assert_eq!(found.verified_trials, 7);
		assert_eq!(found.report_path, "/runs/one/run.json");
		assert_eq!(entries(&path).expect("readable").len(), 1);
		let _ = fs::remove_file(&path);
	}

	#[test]
	fn a_taken_name_is_refused_and_replace_moves_it() {
		let path = temp_ledger("replace");
		let _ = fs::remove_file(&path);
		record(&path, entry("main", 7), false).expect("first record");
		let error = record(&path, entry("main", 2), false).unwrap_err();
		assert!(error.to_string().contains("already recorded"), "{error}");

		record(&path, entry("main", 2), true).expect("replace is allowed");
		assert_eq!(
			resolve(&path, "main")
				.expect("still resolves")
				.verified_trials,
			2
		);
		// The line it used to mean is still in the file: the ledger is append-only.
		assert_eq!(entries(&path).expect("readable").len(), 2);
		let _ = fs::remove_file(&path);
	}

	#[test]
	fn an_unknown_name_and_an_unsafe_one_are_both_refused() {
		let path = temp_ledger("unknown");
		let _ = fs::remove_file(&path);
		record(&path, entry("main", 7), false).expect("first record");
		let error = resolve(&path, "other").unwrap_err();
		assert!(
			error.to_string().contains("no baseline named `other`"),
			"{error}"
		);
		let error = resolve(&path, "../escape").unwrap_err();
		assert!(error.to_string().contains("baseline name"), "{error}");
		let _ = fs::remove_file(&path);
	}

	#[test]
	fn a_corrupt_line_is_refused_rather_than_skipped() {
		let path = temp_ledger("corrupt");
		let _ = fs::remove_file(&path);
		fs::write(&path, "{\"schema_version\":2,\"name\":\"main\"}\n").expect("write");
		let error = entries(&path).unwrap_err();
		assert!(error.to_string().contains("ledger line 1"), "{error}");
		let _ = fs::remove_file(&path);
	}
}
