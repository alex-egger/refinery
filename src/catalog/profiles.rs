//! Intersection-only native tool ceilings for model presets.
//!
//! Role packs remain the capability boundary. These profiles only remove schemas that a
//! preset does not need; they never grant a tool missing from the role or root ceiling.

use crate::model::ModelSpec;

const FULL: &[&str] = pack![
	FILESYSTEM,
	CODE_READ,
	"inspect_crate",
	"find_symbol",
	"ast_query",
	"create_directory",
	"write_file",
	"append_file",
	"patch_lines",
	"move_file",
	"delete_file",
	"refactor_rename",
	"checkpoint_workspace",
	"cargo_check",
	"cargo_fmt",
	"cargo_test",
	"cargo_verify",
	"workspace_diff",
	"delegate_task",
	"swarm_orchestrate",
	"escalate_blocker",
	"commit_host_patch",
	WEB,
	"csv_profile",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"rdap_lookup",
	"cert_history",
	"host_profile",
	"ioc_extract",
	"ioc_check",
	"email_headers",
	"sanctions_check",
	FEDERAL_AWARDS,
	"attack_lookup",
	"advisory_lookup",
	"case_lookup",
	"country_profile",
	"datasheet_lookup",
	"edgar_filing",
	"spc_chart",
	"flight_track",
	"ship_track",
	"sam_lookup",
	"skill",
	"recall",
	"remember",
	SOURCES,
	"ach",
	"decide",
	"dossier_add",
	"dossier_link",
	"dossier_query",
	"web_search",
	"wayback_fetch",
	"wayback_lookup",
	"feed_read",
	"watch",
	"library_search",
	"library_add",
	"xlsx_read",
	"pdf_read",
	"image_read",
	"host_audit",
	"image_gen",
	"pdf_write",
	"shell",
];

const COMPACT: &[&str] = pack![
	FILESYSTEM,
	CODE_READ,
	"inspect_crate",
	"find_symbol",
	"write_file",
	"patch_lines",
	"refactor_rename",
	"cargo_verify",
	"workspace_diff",
	"delegate_task",
	"swarm_orchestrate",
	"escalate_blocker",
	WEB,
	"csv_profile",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"rdap_lookup",
	"cert_history",
	"host_profile",
	"ioc_extract",
	"ioc_check",
	"email_headers",
	"sanctions_check",
	FEDERAL_AWARDS,
	"attack_lookup",
	"advisory_lookup",
	"case_lookup",
	"country_profile",
	"datasheet_lookup",
	"edgar_filing",
	"spc_chart",
	"flight_track",
	"ship_track",
	"sam_lookup",
	"skill",
	"recall",
	"remember",
	"web_search",
	"wayback_fetch",
	"wayback_lookup",
	"feed_read",
	"watch",
	"library_search",
	"xlsx_read",
	SOURCES,
	"ach",
	"decide",
	"pdf_read",
	"image_gen",
	"shell",
];

const MINIMAL: &[&str] = pack![
	FILESYSTEM,
	CODE_READ,
	"find_symbol",
	"write_file",
	"patch_lines",
	"cargo_verify",
	"workspace_diff",
	"delegate_task",
	"swarm_orchestrate",
	"escalate_blocker",
	"web_fetch",
	"csv_profile",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"skill",
	"recall",
	"remember",
	"pdf_read",
	"image_gen",
];

/// The model on this machine. Seven tools whose schemas it can hold at once: it reads, searches,
/// writes and patches, runs a command behind the approval prompt, and draws an image.
const LOCAL: &[&str] = pack![
	FILESYSTEM,
	"grep",
	"write_file",
	"patch_lines",
	"shell",
	"image_gen",
];

/// The same with a vision model beside it, which reads a picture for it.
pub(super) const LOCAL_SEEING: &[&str] = pack![
	FILESYSTEM,
	"grep",
	"write_file",
	"patch_lines",
	"shell",
	"image_gen",
	"image_read",
];

/// The same plus the three tools a swarm needs, for a local model that is allowed to
/// orchestrate. Roughly 14 KB of schema a turn, so it is paid only when
/// `swarm.local_orchestration` asks for it rather than always.
const LOCAL_ORCHESTRATING: &[&str] = pack![
	FILESYSTEM,
	"grep",
	"write_file",
	"patch_lines",
	"shell",
	"image_gen",
	"delegate_task",
	"swarm_orchestrate",
	"escalate_blocker",
];

/// The same, with a vision model beside it.
const LOCAL_SEEING_ORCHESTRATING: &[&str] = pack![
	FILESYSTEM,
	"grep",
	"write_file",
	"patch_lines",
	"shell",
	"image_gen",
	"image_read",
	"delegate_task",
	"swarm_orchestrate",
	"escalate_blocker",
];

/// The tools the model on this machine is offered. A picture is read only where a vision
/// model is on this machine to read it; the swarm tools are offered only where the operator
/// turned `swarm.local_orchestration` on.
fn local_ceiling(vision_here: bool, orchestrate: bool) -> &'static [&'static str] {
	match (vision_here, orchestrate) {
		(false, false) => LOCAL,
		(true, false) => LOCAL_SEEING,
		(false, true) => LOCAL_ORCHESTRATING,
		(true, true) => LOCAL_SEEING_ORCHESTRATING,
	}
}

pub(crate) fn model_tool_ceiling(model: &ModelSpec) -> &'static [&'static str] {
	match model {
		ModelSpec::Cheap | ModelSpec::Hy4 => MINIMAL,
		ModelSpec::Custom(_) => COMPACT,
		ModelSpec::Glm | ModelSpec::Kimi => FULL,
		ModelSpec::Local => local_ceiling(
			crate::models::vision_here(),
			crate::swarm::local_orchestration_enabled(),
		),
	}
}

pub(crate) fn native_tool_allowed(model: &ModelSpec, name: &str) -> bool {
	model_tool_ceiling(model).contains(&name)
}

pub(crate) fn filter_model_tools<I, S>(model: &ModelSpec, tools: I) -> Vec<String>
where
	I: IntoIterator<Item = S>,
	S: AsRef<str>,
{
	tools
		.into_iter()
		.filter(|name| native_tool_allowed(model, name.as_ref()))
		.map(|name| name.as_ref().to_string())
		.collect()
}

#[cfg(test)]
mod tests;
