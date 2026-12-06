//! Compact worktree/delivery projections and their bounded counts.

use serde::Serialize;

use crate::loop_v1::swarm::worktree::{
	ManagedWorktreeInfo, WorktreeMergeClass, worktree_is_actionable,
};

use super::DETAIL_HINT;

const COMPACT_WORKTREE_LIMIT: usize = 12;

/// Bounded counts for the compact worktree/delivery views.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct WorktreeCounts {
	pub(crate) total: usize,
	pub(crate) refinery: usize,
	pub(crate) dirty: usize,
	pub(crate) merged: usize,
	pub(crate) candidate: usize,
	pub(crate) unknown: usize,
	pub(crate) actionable: usize,
	pub(crate) shown: usize,
	pub(crate) omitted: usize,
}

impl WorktreeCounts {
	pub(crate) fn human_summary(&self) -> String {
		format!(
			"worktrees={} refinery={} dirty={} merged={} actionable={} (candidate={} unknown={})",
			self.total,
			self.refinery,
			self.dirty,
			self.merged,
			self.actionable,
			self.candidate,
			self.unknown
		)
	}
}

#[derive(Debug, Serialize)]
pub(crate) struct CompactWorktree {
	branch: String,
	head_sha: String,
	dir: String,
	dirty: bool,
	is_refinery: bool,
	merge_class: WorktreeMergeClass,
}

fn merge_label(class: WorktreeMergeClass) -> &'static str {
	match class {
		WorktreeMergeClass::Merged => "merged",
		WorktreeMergeClass::Candidate => "candidate",
		WorktreeMergeClass::Unknown => "unknown",
	}
}

impl CompactWorktree {
	fn new(wt: &ManagedWorktreeInfo) -> Self {
		Self {
			branch: wt.branch.clone(),
			head_sha: wt.head_sha.clone(),
			dir: wt
				.path
				.file_name()
				.map(|name| name.to_string_lossy().into_owned())
				.unwrap_or_else(|| "?".to_string()),
			dirty: wt.dirty,
			is_refinery: wt.is_refinery,
			merge_class: wt.merge_class,
		}
	}

	pub(crate) fn human_line(&self) -> String {
		format!(
			"  {} {} {} merge={}{}{}",
			self.branch,
			self.head_sha,
			self.dir,
			merge_label(self.merge_class),
			if self.dirty { " [dirty]" } else { "" },
			if self.is_refinery { " [refinery]" } else { "" }
		)
	}
}

pub(crate) fn worktree_entries(
	worktrees: &[ManagedWorktreeInfo],
	compact: bool,
) -> (Vec<CompactWorktree>, usize) {
	if compact {
		let mut shown = Vec::new();
		let mut omitted = 0;
		for wt in worktrees {
			if worktree_is_actionable(wt) || wt.dirty {
				if shown.len() < COMPACT_WORKTREE_LIMIT {
					shown.push(CompactWorktree::new(wt));
				} else {
					omitted += 1;
				}
			}
		}
		(shown, omitted)
	} else {
		(worktrees.iter().map(CompactWorktree::new).collect(), 0)
	}
}

pub(crate) fn worktree_counts(
	worktrees: &[ManagedWorktreeInfo],
	shown: usize,
	omitted: usize,
) -> WorktreeCounts {
	let mut counts = WorktreeCounts {
		total: worktrees.len(),
		shown,
		omitted,
		..WorktreeCounts::default()
	};
	for wt in worktrees {
		if wt.is_refinery {
			counts.refinery += 1;
		}
		if wt.dirty {
			counts.dirty += 1;
		}
		match wt.merge_class {
			WorktreeMergeClass::Merged => counts.merged += 1,
			WorktreeMergeClass::Candidate => counts.candidate += 1,
			WorktreeMergeClass::Unknown => counts.unknown += 1,
		}
		if worktree_is_actionable(wt) {
			counts.actionable += 1;
		}
	}
	counts
}

#[derive(Debug, Serialize)]
pub(crate) struct CompactWorktrees {
	view: &'static str,
	action: &'static str,
	counts: WorktreeCounts,
	entries: Vec<CompactWorktree>,
	hint: &'static str,
}

pub(crate) fn compact_worktrees(worktrees: &[ManagedWorktreeInfo]) -> CompactWorktrees {
	let (entries, omitted) = worktree_entries(worktrees, true);
	CompactWorktrees {
		view: "compact",
		action: "worktrees",
		counts: worktree_counts(worktrees, entries.len(), omitted),
		entries,
		hint: DETAIL_HINT,
	}
}

pub(crate) fn render_compact_worktrees(worktrees: &[ManagedWorktreeInfo]) -> String {
	let compact = compact_worktrees(worktrees);
	let mut lines = vec![compact.counts.human_summary()];
	for entry in &compact.entries {
		lines.push(entry.human_line());
	}
	if compact.entries.is_empty() {
		lines.push("  (no actionable or dirty worktrees)".to_string());
	}
	if compact.counts.omitted > 0 {
		lines.push(format!(
			"... {} more actionable/dirty worktree(s); {}",
			compact.counts.omitted, DETAIL_HINT
		));
	} else {
		lines.push(DETAIL_HINT.to_string());
	}
	lines.join("\n")
}
