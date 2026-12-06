//! Interactive build/source provenance status (`/status`).

use ratatui::text::Line;

use crate::{
	Result,
	loop_v1::{
		build_info::{self, BuildProvenance},
		catalog::NATIVE_TOOL_COUNT,
		swarm::worktree::{head_commit_sha, resolve_repo_layout},
		tools::workspace::WORKSPACE_ROOT,
		tui::InlineTui,
	},
};

fn unknown(value: Option<&str>) -> &str {
	value.unwrap_or("unknown")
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

fn render_report(report: &BuildProvenance) -> String {
	format!(
		"state: {}\nbuild HEAD: {}\ncurrent HEAD: {}\nbuild source: {} ({} inputs)\ncurrent source: {} ({} inputs)\nsource matches: {}\nHEAD matches: {}\nrestart required: {}\nnative tools: {}",
		report.state.as_str(),
		unknown(report.build_head.as_deref()),
		unknown(report.current_head.as_deref()),
		unknown(report.build_source_fingerprint.as_deref()),
		optional_count(report.build_input_count),
		unknown(report.current_source_fingerprint.as_deref()),
		optional_count(report.current_input_count),
		optional_bool(report.source_matches),
		optional_bool(report.head_matches),
		optional_bool(report.restart_required),
		report.native_tool_count,
	)
}

pub(super) fn handle_status_command(tui: &mut InlineTui) -> Result<()> {
	// This is the only Git read needed by /status. Swarm status instead reuses its existing
	// HostGitFacts HEAD and does not call this helper.
	let current_head = resolve_repo_layout(&WORKSPACE_ROOT)
		.ok()
		.and_then(|layout| head_commit_sha(&layout.git_root).ok())
		.filter(|head| !head.trim().is_empty());
	let report = build_info::current(current_head.as_deref(), NATIVE_TOOL_COUNT);
	let lines = render_report(&report)
		.lines()
		.map(|line| Line::from(line.to_string()))
		.collect();
	tui.commit_system_note("build & source status", lines)?;
	Ok(())
}

#[cfg(test)]
mod tests {
	use crate::loop_v1::build_info::{SourceRevision, compare_revisions};

	use super::*;

	#[test]
	fn status_render_shows_build_current_revisions_and_restart_requirement() {
		let report = compare_revisions(
			Some("build-head".to_string()),
			Some("current-head".to_string()),
			Some(SourceRevision::new("fnv1a64:old", 10)),
			Some(SourceRevision::new("fnv1a64:new", 11)),
			24,
		);
		let rendered = render_report(&report);
		assert!(rendered.contains("state: source_drift"), "{rendered}");
		assert!(rendered.contains("build HEAD: build-head"), "{rendered}");
		assert!(
			rendered.contains("current HEAD: current-head"),
			"{rendered}"
		);
		assert!(
			rendered.contains("build source: fnv1a64:old (10 inputs)"),
			"{rendered}"
		);
		assert!(
			rendered.contains("current source: fnv1a64:new (11 inputs)"),
			"{rendered}"
		);
		assert!(rendered.contains("restart required: true"), "{rendered}");
	}

	#[test]
	fn status_render_keeps_unavailable_restart_comparison_unknown() {
		let report = compare_revisions(None, None, None, None, 24);
		let rendered = render_report(&report);
		assert!(rendered.contains("state: unverified"), "{rendered}");
		assert!(rendered.contains("build HEAD: unknown"), "{rendered}");
		assert!(rendered.contains("current HEAD: unknown"), "{rendered}");
		assert!(rendered.contains("restart required: unknown"), "{rendered}");
		assert!(!rendered.contains("restart required: false"), "{rendered}");
	}
}
