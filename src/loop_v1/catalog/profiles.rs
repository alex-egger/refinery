//! Intersection-only native tool ceilings for model presets.
//!
//! Role packs remain the capability boundary. These profiles only remove schemas that a
//! preset does not need; they never grant a tool missing from the role or root ceiling.

use crate::loop_v1::model::ModelSpec;

const FULL: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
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
	"web_fetch",
	"docs_search",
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
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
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
	"source_search",
	"source_open",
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

const COMPACT: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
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
	"web_fetch",
	"docs_search",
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
	"contract_lookup",
	"congress_search",
	"govinfo_search",
	"crs_search",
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
	"source_search",
	"source_open",
	"ach",
	"decide",
	"pdf_read",
	"image_gen",
	"shell",
];

const MINIMAL: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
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
const LOCAL: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"write_file",
	"patch_lines",
	"shell",
	"image_gen",
];

/// The same with a vision model beside it, which reads a picture for it.
pub(super) const LOCAL_SEEING: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"write_file",
	"patch_lines",
	"shell",
	"image_gen",
	"image_read",
];

/// The tools the model on this machine is offered. A picture is read only where a vision model is
/// on this machine to read it.
fn local_ceiling(vision_here: bool) -> &'static [&'static str] {
	if vision_here { LOCAL_SEEING } else { LOCAL }
}

pub(crate) fn model_tool_ceiling(model: &ModelSpec) -> &'static [&'static str] {
	match model {
		ModelSpec::Cheap | ModelSpec::Hy4 => MINIMAL,
		ModelSpec::Custom(_) => COMPACT,
		ModelSpec::Glm | ModelSpec::Kimi => FULL,
		ModelSpec::Local => local_ceiling(crate::loop_v1::models::vision_here()),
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
mod tests {
	use super::*;

	#[test]
	fn ceilings_are_nested_and_commit_and_shell_are_strong_root_only() {
		for name in MINIMAL {
			assert!(COMPACT.contains(name), "{name}");
		}
		for name in COMPACT {
			assert!(FULL.contains(name), "{name}");
		}
		for model in [ModelSpec::Cheap, ModelSpec::Hy4] {
			assert!(!native_tool_allowed(&model, "shell"));
			assert!(!native_tool_allowed(&model, "commit_host_patch"));
		}
		assert!(native_tool_allowed(&ModelSpec::Kimi, "shell"));
		assert!(native_tool_allowed(&ModelSpec::Kimi, "commit_host_patch"));
		// Any model named in the config gets `shell` too: each command waits for the user.
		let custom = ModelSpec::Custom("provider/model".to_string());
		assert!(native_tool_allowed(&custom, "shell"));
		assert!(!native_tool_allowed(&custom, "commit_host_patch"));
	}

	#[test]
	fn the_local_model_gets_seven_tools_and_no_swarm() {
		let local = ModelSpec::Local;
		assert_eq!(model_tool_ceiling(&local).len(), 7);
		for name in [
			"read_file",
			"write_file",
			"patch_lines",
			"grep",
			"shell",
			"read_directory",
			"image_gen",
		] {
			assert!(native_tool_allowed(&local, name), "{name}");
		}
		for withheld in [
			"delegate_task",
			"swarm_orchestrate",
			"commit_host_patch",
			"cargo_verify",
		] {
			assert!(!native_tool_allowed(&local, withheld), "{withheld}");
		}
	}

	#[test]
	fn the_model_on_this_machine_reads_a_picture_only_with_a_vision_model_beside_it() {
		assert_eq!(local_ceiling(false).len(), 7);
		let seeing = local_ceiling(true);
		assert_eq!(seeing.len(), 8);
		// The same seven, in the same order, and then the one that reads a picture.
		assert_eq!(&seeing[..7], LOCAL);
		assert_eq!(seeing[7], "image_read");
	}

	#[test]
	fn filtering_preserves_role_order_without_widening() {
		assert_eq!(
			filter_model_tools(
				&ModelSpec::Cheap,
				[
					"read_file",
					"shell",
					"pdf_read",
					"not_a_tool",
					"patch_lines"
				],
			),
			["read_file", "pdf_read", "patch_lines"]
		);
	}
}
