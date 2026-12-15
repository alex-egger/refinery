//! Interactive build/source provenance status (`/status`).

use ratatui::text::Line;

use refinery_base::{
	Result,
	build_info::{self, BuildProvenance},
};
use refinery_swarm::worktree::{head_commit_sha, resolve_repo_layout};
use refinery_toolpack::NATIVE_TOOL_COUNT;
use refinery_tools::workspace::WORKSPACE_ROOT;
use refinery_tui::FrontEnd;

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

pub(super) fn handle_status_command(tui: &mut dyn FrontEnd) -> Result<()> {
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
mod tests;
