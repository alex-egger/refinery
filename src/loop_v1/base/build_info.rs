//! Build-time and on-demand source provenance for the running host.
//!
//! The generated constants describe the compiled package. [`current`] deliberately re-reads
//! package inputs on every call so a long-lived process can observe source changes without a
//! process-lifetime cache hiding the drift.

use std::path::Path;

use serde::Serialize;

mod fingerprint;

mod generated {
	include!(concat!(env!("OUT_DIR"), "/build_provenance.rs"));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvenanceState {
	Match,
	HeadDrift,
	SourceDrift,
	Unverified,
}

impl ProvenanceState {
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Match => "match",
			Self::HeadDrift => "head_drift",
			Self::SourceDrift => "source_drift",
			Self::Unverified => "unverified",
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceRevision {
	pub fingerprint: String,
	pub input_count: usize,
}

impl SourceRevision {
	pub fn new(fingerprint: impl Into<String>, input_count: usize) -> Self {
		Self {
			fingerprint: fingerprint.into(),
			input_count,
		}
	}
}

/// Compare complete source identities without collapsing unavailable data into `false`.
pub fn compare_source_revisions(
	expected: Option<&SourceRevision>,
	current: Option<&SourceRevision>,
) -> Option<bool> {
	match (expected, current) {
		(Some(expected), Some(current)) => Some(
			expected.fingerprint == current.fingerprint
				&& expected.input_count == current.input_count,
		),
		_ => None,
	}
}

/// Recompute a source revision for any active package/workspace root (including a task
/// worktree). There is deliberately no process-lifetime cache: every call observes current bytes.
pub fn source_revision_at(package_root: &Path) -> Option<SourceRevision> {
	fingerprint::fingerprint_package(package_root)
		.ok()
		.map(|report| SourceRevision::new(report.fingerprint, report.input_count))
}

/// Compute checkpoint provenance from an already-captured, complete package byte set.
pub(crate) fn source_revision_from_captured<'a, I>(
	package_root: &Path,
	captured: I,
) -> Option<SourceRevision>
where
	I: IntoIterator<Item = (&'a str, &'a [u8])>,
{
	fingerprint::fingerprint_captured_package(package_root, captured)
		.ok()
		.map(|report| SourceRevision::new(report.fingerprint, report.input_count))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BuildProvenance {
	pub build_head: Option<String>,
	pub current_head: Option<String>,
	pub build_source_fingerprint: Option<String>,
	pub current_source_fingerprint: Option<String>,
	pub build_input_count: Option<usize>,
	pub current_input_count: Option<usize>,
	pub source_matches: Option<bool>,
	pub head_matches: Option<bool>,
	pub state: ProvenanceState,
	pub restart_required: Option<bool>,
	/// Running built-in capability count, not a claim about source freshness.
	pub native_tool_count: usize,
}

fn known_head(head: Option<String>) -> Option<String> {
	head.and_then(|head| {
		let trimmed = head.trim();
		(!trimmed.is_empty() && trimmed != "unknown").then(|| trimmed.to_string())
	})
}

fn source_parts(source: Option<SourceRevision>) -> (Option<String>, Option<usize>) {
	source.map_or((None, None), |source| {
		(Some(source.fingerprint), Some(source.input_count))
	})
}

/// Pure provenance comparison. Unknown inputs never collapse into a negative (`false`) match.
pub fn compare_revisions(
	build_head: Option<String>,
	current_head: Option<String>,
	build_source: Option<SourceRevision>,
	current_source: Option<SourceRevision>,
	native_tool_count: usize,
) -> BuildProvenance {
	let build_head = known_head(build_head);
	let current_head = known_head(current_head);
	let source_matches =
		compare_source_revisions(build_source.as_ref(), current_source.as_ref());
	let head_matches = match (&build_head, &current_head) {
		(Some(build), Some(current)) => Some(build == current),
		_ => None,
	};
	let state = match (source_matches, head_matches) {
		(Some(false), _) => ProvenanceState::SourceDrift,
		(Some(true), Some(false)) => ProvenanceState::HeadDrift,
		(Some(true), Some(true)) => ProvenanceState::Match,
		_ => ProvenanceState::Unverified,
	};
	let restart_required = match source_matches {
		Some(false) => Some(true),
		Some(true) if head_matches.is_some() => Some(false),
		_ => None,
	};
	let (build_source_fingerprint, build_input_count) = source_parts(build_source);
	let (current_source_fingerprint, current_input_count) = source_parts(current_source);

	BuildProvenance {
		build_head,
		current_head,
		build_source_fingerprint,
		current_source_fingerprint,
		build_input_count,
		current_input_count,
		source_matches,
		head_matches,
		state,
		restart_required,
		native_tool_count,
	}
}

/// Compute the current package fingerprint on demand and compare it with generated build facts.
/// `current_head` should come from the host Git snapshot when one is already available.
pub fn current(current_head: Option<&str>, native_tool_count: usize) -> BuildProvenance {
	let build_source = match (
		generated::BUILD_SOURCE_FINGERPRINT,
		generated::BUILD_INPUT_COUNT,
	) {
		(Some(fingerprint), Some(input_count)) => {
			Some(SourceRevision::new(fingerprint, input_count))
		}
		_ => None,
	};
	let current_source = source_revision_at(Path::new(env!("CARGO_MANIFEST_DIR")));
	compare_revisions(
		generated::BUILD_HEAD.map(str::to_string),
		current_head.map(str::to_string),
		build_source,
		current_source,
		native_tool_count,
	)
}

fn optional_bool(value: Option<bool>) -> &'static str {
	match value {
		Some(true) => "true",
		Some(false) => "false",
		None => "unknown",
	}
}

fn optional_count(value: Option<usize>) -> String {
	value.map_or_else(|| "unknown".to_string(), |count| count.to_string())
}

impl BuildProvenance {
	/// Recover the current revision already computed by [`current`] without hashing again.
	pub fn current_source_revision(&self) -> Option<SourceRevision> {
		match (
			self.current_source_fingerprint.as_ref(),
			self.current_input_count,
		) {
			(Some(fingerprint), Some(input_count)) => {
				Some(SourceRevision::new(fingerprint.clone(), input_count))
			}
			_ => None,
		}
	}

	/// Concise status line; complete revisions and fingerprints remain in the JSON object.
	pub fn human_summary(&self) -> String {
		format!(
			"Build: state={} restart_required={} source_match={} head_match={} inputs={}/{} native_tools={}",
			self.state.as_str(),
			optional_bool(self.restart_required),
			optional_bool(self.source_matches),
			optional_bool(self.head_matches),
			optional_count(self.build_input_count),
			optional_count(self.current_input_count),
			self.native_tool_count,
		)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn source(fingerprint: &str) -> Option<SourceRevision> {
		Some(SourceRevision::new(fingerprint, 7))
	}

	fn compare(
		build_head: Option<&str>,
		current_head: Option<&str>,
		build_source: Option<SourceRevision>,
		current_source: Option<SourceRevision>,
	) -> BuildProvenance {
		compare_revisions(
			build_head.map(str::to_string),
			current_head.map(str::to_string),
			build_source,
			current_source,
			24,
		)
	}

	#[test]
	fn provenance_truth_table_preserves_unknowns() {
		let matched = compare(Some("aaa"), Some("aaa"), source("one"), source("one"));
		assert_eq!(matched.state, ProvenanceState::Match);
		assert_eq!(matched.source_matches, Some(true));
		assert_eq!(matched.head_matches, Some(true));
		assert_eq!(matched.restart_required, Some(false));

		let head_drift = compare(Some("aaa"), Some("bbb"), source("one"), source("one"));
		assert_eq!(head_drift.state, ProvenanceState::HeadDrift);
		assert_eq!(head_drift.restart_required, Some(false));

		let source_drift = compare(Some("aaa"), Some("aaa"), source("one"), source("two"));
		assert_eq!(source_drift.state, ProvenanceState::SourceDrift);
		assert_eq!(source_drift.restart_required, Some(true));

		let source_drift_without_head = compare(None, None, source("one"), source("two"));
		assert_eq!(
			source_drift_without_head.state,
			ProvenanceState::SourceDrift
		);
		assert_eq!(source_drift_without_head.head_matches, None);
		assert_eq!(source_drift_without_head.restart_required, Some(true));

		let unknown_source = compare(Some("aaa"), Some("bbb"), None, source("one"));
		assert_eq!(unknown_source.state, ProvenanceState::Unverified);
		assert_eq!(unknown_source.source_matches, None);
		assert_eq!(unknown_source.head_matches, Some(false));
		assert_eq!(unknown_source.restart_required, None);

		let unknown_current_source = compare(Some("aaa"), Some("aaa"), source("one"), None);
		assert_eq!(unknown_current_source.state, ProvenanceState::Unverified);
		assert_eq!(unknown_current_source.restart_required, None);

		let unknown_head = compare(None, Some("bbb"), source("one"), source("one"));
		assert_eq!(unknown_head.state, ProvenanceState::Unverified);
		assert_eq!(unknown_head.source_matches, Some(true));
		assert_eq!(unknown_head.head_matches, None);
		assert_eq!(unknown_head.restart_required, None);

		let unknown = compare(None, None, None, None);
		assert_eq!(unknown.state, ProvenanceState::Unverified);
		assert_eq!(unknown.source_matches, None);
		assert_eq!(unknown.head_matches, None);
		assert_eq!(unknown.restart_required, None);
	}

	#[test]
	fn input_count_is_part_of_source_identity() {
		let report = compare_revisions(
			None,
			None,
			Some(SourceRevision::new("same", 1)),
			Some(SourceRevision::new("same", 2)),
			24,
		);
		assert_eq!(report.source_matches, Some(false));
		assert_eq!(report.state, ProvenanceState::SourceDrift);
		assert_eq!(report.restart_required, Some(true));
	}

	#[test]
	fn actual_package_fingerprint_is_available_and_recomputed() {
		let first = current(None, 24);
		let second = current(None, 24);
		assert!(first.current_source_fingerprint.is_some());
		assert_eq!(
			first.current_source_fingerprint,
			second.current_source_fingerprint
		);
		assert_eq!(first.current_input_count, second.current_input_count);
		assert!(first.current_input_count.is_some_and(|count| count > 0));
		println!(
			"fingerprint_input_count={} fingerprint={}",
			first.current_input_count.unwrap_or_default(),
			first
				.current_source_fingerprint
				.as_deref()
				.unwrap_or("unknown")
		);
	}
}
