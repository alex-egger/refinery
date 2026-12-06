//! Human-readable and compact projections of Convoy/worktree state for `swarm_orchestrate`.
//!
//! Compact projections are additive and bounded: they deliberately exclude full prompts,
//! evidence detail arrays, artifact transcripts, and retry logs. Full detail remains available
//! with `summary_only:false`.

mod convoy;
mod status;
mod worktrees;

pub(crate) use convoy::{
	COMPACT_CONVOY_LIMIT, compact_convoy_list, compact_convoy_show,
	render_compact_convoy_list, render_compact_convoy_show, render_convoy,
};
pub(crate) use status::{ConvoyActionCounts, HostGitFacts, render_status_human, status_view};
pub(crate) use worktrees::{compact_worktrees, render_compact_worktrees};

const COMPACT_SUMMARY_CHARS: usize = 160;
const DETAIL_HINT: &str = "set summary_only:false for full detail";

fn clip_chars(value: &str, limit: usize) -> String {
	value.chars().take(limit).collect()
}

fn bounded_first_line(value: &str) -> Option<String> {
	let line = value.lines().next().unwrap_or_default().trim();
	if line.is_empty() {
		None
	} else {
		Some(clip_chars(line, COMPACT_SUMMARY_CHARS))
	}
}
