//! Bounded structured result capture from delegated workers.
//!
//! The worker contract is unchanged: the runner still returns the raw final text as
//! [`WorkerOutcome::Completed`](crate::swarm::delegate::WorkerOutcome::Completed).
//! Parsing happens at the finish/report boundary. A missing, malformed, or invalid
//! `[[WORKER_RESULT]]` section simply yields a bounded concise fallback summary, so output
//! validity never affects Convoy DAG completion in this slice.

use serde::{Deserialize, Serialize};

/// Marker that introduces the machine-readable last section of a worker result.
pub(crate) const WORKER_RESULT_MARKER: &str = "[[WORKER_RESULT]]";

/// Only the tail of large outputs is scanned; older/longer prose cannot stall parsing.
const SCAN_WINDOW_BYTES: usize = 32 * 1024;
const SUMMARY_MAX_CHARS: usize = 240;
const LIST_MAX_ITEMS: usize = 8;
const ITEM_MAX_CHARS: usize = 240;
const ARTIFACT_SUMMARY_MAX_CHARS: usize = 1024;
const FINDINGS_IN_ARTIFACT: usize = 3;
const FINDING_IN_ARTIFACT_CHARS: usize = 96;
const VERIFICATION_IN_ARTIFACT_CHARS: usize = 160;

/// Clip on Unicode scalar boundaries, reserving one character for an ellipsis when truncated.
pub(crate) fn clip_chars(text: &str, max: usize) -> String {
	if max == 0 {
		return String::new();
	}
	if text.chars().count() <= max {
		return text.to_string();
	}
	let mut clipped: String = text.chars().take(max - 1).collect();
	clipped.push('…');
	clipped
}

/// The same concise three-line summary used by legacy report paths, but strictly bounded.
pub(crate) fn concise_summary(text: &str, max_chars: usize) -> String {
	let cleaned = text
		.lines()
		.map(str::trim)
		.filter(|line| !line.is_empty())
		.take(3)
		.collect::<Vec<_>>()
		.join(" ");
	clip_chars(&cleaned, max_chars)
}

/// Status declared by a worker's final structured section.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkerResultStatus {
	#[default]
	Complete,
	Blocked,
}

impl WorkerResultStatus {
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Complete => "complete",
			Self::Blocked => "blocked",
		}
	}
}

/// Structured capture requested from the last output section of a worker.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StructuredWorkerResult {
	pub status: WorkerResultStatus,
	#[serde(skip_serializing_if = "String::is_empty")]
	pub summary: String,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub findings: Vec<String>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub changed_files: Vec<String>,
	#[serde(skip_serializing_if = "String::is_empty")]
	pub verification: String,
}

impl StructuredWorkerResult {
	/// Return a bounded summary suitable for manifests and human reports.
	pub(crate) fn bounded_summary(&self) -> String {
		clip_chars(self.summary.trim(), SUMMARY_MAX_CHARS)
	}

	/// Return a bounded artifact summary for a Convoy task node.
	///
	/// For legacy/plain results this is exactly the former concise summary. Structured results
	/// add a few bounded findings and the verification note; multi-kilobyte raw prose is never
	/// persisted here.
	pub(crate) fn artifact_summary(&self) -> String {
		let mut parts = Vec::new();
		// A blocked worker must never be silently rendered as a normal completion artifact.
		if self.status == WorkerResultStatus::Blocked {
			parts.push("status: blocked".to_string());
		}
		let summary = self.bounded_summary();
		if !summary.is_empty() {
			parts.push(summary);
		}
		if !self.findings.is_empty() {
			let findings = self
				.findings
				.iter()
				.take(FINDINGS_IN_ARTIFACT)
				.map(|item| clip_chars(item.trim(), FINDING_IN_ARTIFACT_CHARS))
				.filter(|item| !item.is_empty())
				.collect::<Vec<_>>()
				.join("; ");
			if !findings.is_empty() {
				parts.push(format!("findings: {findings}"));
			}
		}
		if !self.verification.trim().is_empty() {
			parts.push(format!(
				"verification: {}",
				clip_chars(self.verification.trim(), VERIFICATION_IN_ARTIFACT_CHARS)
			));
		}
		clip_chars(&parts.join(" | "), ARTIFACT_SUMMARY_MAX_CHARS)
	}

	/// Apply all capture bounds to a deserialized result.
	fn bounded(mut self) -> Self {
		self.summary = clip_chars(self.summary.trim(), SUMMARY_MAX_CHARS);
		self.verification = clip_chars(self.verification.trim(), SUMMARY_MAX_CHARS);
		for list in [&mut self.findings, &mut self.changed_files] {
			list.truncate(LIST_MAX_ITEMS);
			for item in list.iter_mut() {
				*item = clip_chars(item.trim(), ITEM_MAX_CHARS);
			}
			list.retain(|item| !item.is_empty());
		}
		self
	}
}

/// Drop the whole final `[[WORKER_RESULT]]` section structurally before deriving prose.
///
/// Anything from the last marker to the end is machine output: a malformed or mismatched fence,
/// a JSON array instead of an object, or arbitrary trailing prose must never be mistaken for the
/// worker's concise human result, even when the marker is outside the parse scan window.
fn fallback_summary(raw: &str) -> String {
	let prose = raw
		.rfind(WORKER_RESULT_MARKER)
		.map_or(raw, |marker_at| &raw[..marker_at]);
	concise_summary(prose, SUMMARY_MAX_CHARS)
}

/// Parse the last `[[WORKER_RESULT]]` fenced JSON object, falling back to a bounded summary.
///
/// Unknown JSON fields are ignored and missing fields default. Any malformed marker, fence,
/// or JSON document falls back to the legacy concise-summary behavior instead of panicking.
pub(crate) fn parse_structured_worker_result(raw: &str) -> StructuredWorkerResult {
	let fallback = || StructuredWorkerResult {
		status: WorkerResultStatus::Complete,
		summary: fallback_summary(raw),
		..StructuredWorkerResult::default()
	};
	let Some(document) = extract_last_fenced_json(raw) else {
		return fallback();
	};
	let Ok(value) = serde_json::from_str::<serde_json::Value>(&document) else {
		return fallback();
	};
	match serde_json::from_value::<StructuredWorkerResult>(value) {
		Ok(parsed) => parsed.bounded(),
		Err(_) => fallback(),
	}
}

/// Bounded structured/fallback summary to persist as a Convoy task's artifact summary.
pub(crate) fn artifact_summary_for_raw(raw: &str) -> String {
	parse_structured_worker_result(raw).artifact_summary()
}

/// Append a bounded git diff note without reintroducing multi-kilobyte raw output.
pub(crate) fn artifact_summary_with_diff(summary: &str, diff_stat: &str) -> String {
	let diff = clip_chars(diff_stat.trim(), SUMMARY_MAX_CHARS);
	if diff.is_empty() {
		summary.to_string()
	} else {
		clip_chars(&format!("{summary}\n\n{diff}"), ARTIFACT_SUMMARY_MAX_CHARS)
	}
}

/// UTF-8-safe tail window used for marker scanning.
fn tail_window(raw: &str) -> &str {
	let mut start = raw.len().saturating_sub(SCAN_WINDOW_BYTES);
	while start < raw.len() && !raw.is_char_boundary(start) {
		start += 1;
	}
	&raw[start..]
}

/// Extract the fenced JSON object following the *last* marker in the scan window.
fn extract_last_fenced_json(raw: &str) -> Option<String> {
	let window = tail_window(raw);
	let marker_at = window.rfind(WORKER_RESULT_MARKER)?;
	let after_marker = window[marker_at + WORKER_RESULT_MARKER.len()..].trim_start();
	let (fence_line, body_and_rest) = after_marker.split_once('\n')?;
	let language = fence_line.trim().strip_prefix("```")?.trim();
	if !language.is_empty() && !language.eq_ignore_ascii_case("json") {
		return None;
	}
	let close_at = body_and_rest.find("```")?;
	let document = body_and_rest[..close_at].trim();
	if document.is_empty() {
		return None;
	}
	Some(document.to_string())
}

#[cfg(test)]
mod tests;
