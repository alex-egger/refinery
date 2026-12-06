//! The integration status view: verification, host facts, landing state, next action.

use serde::Serialize;

use crate::loop_v1::{
	build_info::{self, BuildProvenance, SourceRevision, compare_source_revisions},
	catalog::NATIVE_TOOL_COUNT,
	swarm::{EvidenceKind, worktree::ManagedWorktreeInfo},
	tools::workspace::{VerificationTracker, WORKSPACE_VERIFY},
};

use super::DETAIL_HINT;
use super::worktrees::{CompactWorktree, WorktreeCounts, worktree_counts, worktree_entries};

const COMPACT_PATH_LIMIT: usize = 8;

#[derive(Debug, Serialize)]
pub(crate) struct VerificationStatus {
	verified_source_revision: Option<String>,
	verified_input_count: Option<usize>,
	current_matches: Option<bool>,
	state: &'static str,
}

pub(crate) fn verification_status(
	tracker: &VerificationTracker,
	current: Option<&SourceRevision>,
) -> VerificationStatus {
	let verified = tracker.verified_source_revision();
	let current_matches = compare_source_revisions(verified.as_ref(), current);
	let state = if current.is_none() {
		"unknown"
	} else if verified.is_some() {
		if current_matches == Some(true) {
			"current"
		} else {
			"stale"
		}
	} else if tracker.needs_verification() {
		"pending"
	} else {
		"unrecorded"
	};
	VerificationStatus {
		verified_source_revision: verified
			.as_ref()
			.map(|revision| revision.fingerprint.clone()),
		verified_input_count: verified.as_ref().map(|revision| revision.input_count),
		current_matches,
		state,
	}
}

fn verification_line(tracker: &VerificationTracker, build: &BuildProvenance) -> String {
	let current = build.current_source_revision();
	let status = verification_status(tracker, current.as_ref());
	format!(
		"Verification: state={} verified_rev={} inputs={} current_match={}",
		status.state,
		status
			.verified_source_revision
			.as_deref()
			.unwrap_or("unknown"),
		status
			.verified_input_count
			.map_or_else(|| "unknown".to_string(), |count| count.to_string()),
		status
			.current_matches
			.map_or_else(|| "unknown".to_string(), |matches| matches.to_string()),
	)
}

pub(super) fn evidence_kind_label(kind: EvidenceKind) -> &'static str {
	match kind {
		EvidenceKind::WorkerReport => "worker_report",
		EvidenceKind::Landed => "landed",
	}
}

/// Read-only host facts collected by the dispatch layer. `porcelain` is the raw status text;
/// `landed_verified` is only true when Git ancestry/landed evidence proves integration.
#[derive(Debug, Clone, Default)]
pub(crate) struct HostGitFacts {
	pub(crate) branch: Option<String>,
	pub(crate) head_sha: Option<String>,
	pub(crate) porcelain: Option<String>,
	pub(crate) landed_verified: bool,
}

#[derive(Debug, Serialize)]
struct HostStatusView {
	branch: String,
	head_sha: String,
	dirty: Option<bool>,
	clean_verified: bool,
	landing_state: &'static str,
	changed_paths: Vec<String>,
	untracked_paths: Vec<String>,
	omitted_paths: usize,
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct ConvoyActionCounts {
	pub(crate) ready_for_refinery: usize,
	pub(crate) running: usize,
	pub(crate) escalated: usize,
	pub(crate) unresolved_escalations: usize,
}

#[derive(Debug, Serialize)]
pub(crate) struct StatusView {
	view: &'static str,
	action: &'static str,
	build: BuildProvenance,
	verification: VerificationStatus,
	host: HostStatusView,
	convoy: ConvoyActionCounts,
	worktrees: WorktreeCounts,
	#[serde(skip_serializing_if = "Option::is_none")]
	worktree_entries: Option<Vec<CompactWorktree>>,
	recommended_next_action: String,
	hint: &'static str,
}

fn landing_state(facts: &HostGitFacts, dirty: Option<bool>) -> &'static str {
	match dirty {
		Some(true) => "present_but_uncommitted",
		Some(false) => {
			let on_main = facts
				.branch
				.as_deref()
				.is_some_and(|branch| branch == "main" || branch == "master");
			if on_main && facts.landed_verified {
				"landed"
			} else if on_main {
				"clean_main_unverified"
			} else {
				"committed_not_landed"
			}
		}
		None => "unknown",
	}
}

fn recommend_next_action(
	state: &str,
	convoy: &ConvoyActionCounts,
	worktrees: &WorktreeCounts,
) -> String {
	if state == "present_but_uncommitted" {
		"Commit or stash host changes before Refinery; this read did not mutate Git."
			.to_string()
	} else if convoy.escalated > 0 || convoy.unresolved_escalations > 0 {
		"Resolve or requeue the escalation(s) before attempting another merge.".to_string()
	} else if convoy.ready_for_refinery > 0 {
		"Run action=refinery to verify and integrate the ready branches.".to_string()
	} else if convoy.running > 0 {
		"Wait for running tasks and re-check with action=status.".to_string()
	} else if worktrees.actionable > 0 {
		"Inspect actionable worktrees with action=worktrees, summary_only:false.".to_string()
	} else {
		"No actionable delivery step is proven; inspect action=show, summary_only:false."
			.to_string()
	}
}

pub(crate) fn status_view(
	facts: &HostGitFacts,
	worktrees: &[ManagedWorktreeInfo],
	convoy: ConvoyActionCounts,
	compact: bool,
) -> StatusView {
	let dirty = facts.porcelain.as_deref().map(|s| !s.trim().is_empty());
	let (changed, untracked) = facts
		.porcelain
		.as_deref()
		.map(crate::loop_v1::swarm::worktree::classify_porcelain_paths)
		.unwrap_or_default();
	let path_limit = if compact {
		COMPACT_PATH_LIMIT
	} else {
		usize::MAX
	};
	let omitted_paths =
		changed.len().saturating_sub(path_limit) + untracked.len().saturating_sub(path_limit);
	let (entries, omitted_wt) = worktree_entries(worktrees, compact);
	let counts = worktree_counts(worktrees, entries.len(), omitted_wt);
	let state = landing_state(facts, dirty);
	let recommended = recommend_next_action(state, &convoy, &counts);
	let build = build_info::current(facts.head_sha.as_deref(), NATIVE_TOOL_COUNT);
	let verification =
		verification_status(&WORKSPACE_VERIFY, build.current_source_revision().as_ref());
	StatusView {
		build,
		verification,
		view: if compact { "compact" } else { "full" },
		action: "status",
		host: HostStatusView {
			branch: facts
				.branch
				.clone()
				.unwrap_or_else(|| "unknown".to_string()),
			head_sha: facts
				.head_sha
				.clone()
				.unwrap_or_else(|| "unknown".to_string()),
			clean_verified: dirty == Some(false),
			dirty,
			landing_state: state,
			changed_paths: changed.into_iter().take(path_limit).collect(),
			untracked_paths: untracked.into_iter().take(path_limit).collect(),
			omitted_paths,
		},
		convoy,
		worktrees: counts,
		worktree_entries: if compact { None } else { Some(entries) },
		recommended_next_action: recommended,
		hint: DETAIL_HINT,
	}
}

pub(crate) fn render_status_human(view: &StatusView) -> String {
	let host = &view.host;
	let mut lines = vec![format!(
		"Integration status ({})\nHost: branch={} head={} dirty={} landing={} clean_verified={}",
		view.view,
		host.branch,
		host.head_sha,
		host.dirty
			.map_or_else(|| "unknown".to_string(), |d| d.to_string()),
		host.landing_state,
		host.clean_verified
	)];
	lines.push(view.build.human_summary());
	lines.push(verification_line(&WORKSPACE_VERIFY, &view.build));
	if !host.changed_paths.is_empty() {
		lines.push(format!("  changed: {}", host.changed_paths.join(", ")));
	}
	if !host.untracked_paths.is_empty() {
		lines.push(format!("  untracked: {}", host.untracked_paths.join(", ")));
	}
	if host.omitted_paths > 0 {
		lines.push(format!(
			"  ... {} more path(s); full paths via workspace_diff or summary_only:false",
			host.omitted_paths
		));
	}
	lines.push(format!(
		"Convoy: ready={} running={} escalated={} unresolved={}",
		view.convoy.ready_for_refinery,
		view.convoy.running,
		view.convoy.escalated,
		view.convoy.unresolved_escalations
	));
	lines.push(view.worktrees.human_summary());
	if let Some(entries) = &view.worktree_entries {
		for entry in entries {
			lines.push(entry.human_line());
		}
	}
	if view.worktrees.omitted > 0 {
		lines.push(format!(
			"  ... {} more worktree(s); {}",
			view.worktrees.omitted, DETAIL_HINT
		));
	}
	lines.push(format!("Next: {}", view.recommended_next_action));
	lines.push("Full diff/paths: workspace_diff. Full state: summary_only:false.".to_string());
	lines.join("\n")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn external_source_edit_makes_verification_stale() {
		let root =
			std::env::temp_dir().join(format!("agent-loop-status-rev-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&root);
		std::fs::create_dir_all(root.join("src")).unwrap();
		std::fs::write(
			root.join("Cargo.toml"),
			"[package]\nname='status-rev'\nversion='0.1.0'\n",
		)
		.unwrap();
		std::fs::create_dir_all(root.join("crates/base")).unwrap();
		std::fs::write(root.join("crates/base/build.rs"), "fn main() {}\n").unwrap();
		std::fs::write(root.join("src/lib.rs"), "pub fn before() {}\n").unwrap();
		let tracker = VerificationTracker::new();
		let verified = crate::loop_v1::build_info::source_revision_at(&root).unwrap();
		assert!(tracker.record_full_verify_for_gen(0, Some(verified.clone())));
		assert_eq!(
			verification_status(&tracker, Some(&verified)).state,
			"current"
		);
		std::fs::write(root.join("src/lib.rs"), "pub fn after() {}\n").unwrap();
		let current = crate::loop_v1::build_info::source_revision_at(&root).unwrap();
		let view = verification_status(&tracker, Some(&current));
		assert_eq!(view.state, "stale");
		assert_eq!(view.current_matches, Some(false));
		assert_eq!(
			view.verified_source_revision.as_deref(),
			Some(verified.fingerprint.as_str())
		);
		let _ = std::fs::remove_dir_all(root);
	}
	#[test]
	fn status_view_distinguishes_uncommitted_from_unverified_main() {
		let facts = HostGitFacts {
			branch: Some("main".into()),
			head_sha: Some("abc123".into()),
			porcelain: Some(" M src/main.rs\n?? scratch.txt\n".into()),
			landed_verified: false,
		};
		let view = status_view(&facts, &[], ConvoyActionCounts::default(), true);
		assert_eq!(view.host.landing_state, "present_but_uncommitted");
		assert_eq!(view.host.dirty, Some(true));
		assert_eq!(view.host.changed_paths, vec!["src/main.rs"]);
		assert_eq!(view.host.untracked_paths, vec!["scratch.txt"]);
		assert!(view.recommended_next_action.contains("Commit or stash"));

		let clean = HostGitFacts {
			porcelain: Some(String::new()),
			..facts
		};
		let view = status_view(&clean, &[], ConvoyActionCounts::default(), true);
		assert_eq!(view.host.landing_state, "clean_main_unverified");
		assert!(view.host.clean_verified);
	}

	#[test]
	fn status_json_is_compact_and_full_keeps_paths() {
		let facts = HostGitFacts {
			branch: Some("feature".into()),
			head_sha: Some("deadbeefcafe".into()),
			porcelain: Some(" M one\n M two\n?? three\n".into()),
			landed_verified: true,
		};
		let compact = status_view(&facts, &[], ConvoyActionCounts::default(), true);
		let json = serde_json::to_string(&compact).expect("compact status JSON");
		assert!(json.contains("\"view\":\"compact\""), "{json}");
		assert!(json.contains("\"build\""), "{json}");
		assert!(json.contains("\"restart_required\""), "{json}");
		assert_eq!(compact.build.native_tool_count, NATIVE_TOOL_COUNT);
		assert!(
			compact
				.build
				.current_input_count
				.is_some_and(|count| count > 0)
		);
		let human = render_status_human(&compact);
		assert!(human.contains("Build: state="), "{human}");
		assert!(!json.contains("worktree_entries"), "{json}");
		assert!(!json.contains("\"landed\""), "{json}");
		let full = status_view(&facts, &[], ConvoyActionCounts::default(), false);
		let full_json = serde_json::to_string(&full).expect("full status JSON");
		assert!(full_json.contains("worktree_entries"), "{full_json}");
		assert!(full_json.contains("\"view\":\"full\""));
	}
}
