//! Native workspace tool suite and MCP tool registry assembly.
//!
//! Submodules:
//! - [`workspace`]: Path sandboxing inside the canonical workspace root, typed `LINE#HASH`
//!   anchors, glob compilation, and [`WORKSPACE_VERIFY`](workspace::WORKSPACE_VERIFY) tracking.
//! - [`fs_read`]: Directory tree listing (`read_directory`) and anchored file spans (`read_file`).
//! - [`outline`]: Structural declaration & Markdown heading outlines (`file_outline`).
//! - [`grep`]: Regex content search with merged context windows (`grep`).
//! - [`fs_write`]: Atomic hash-anchored file patching (`patch_lines`), `append_file`, and mutations.
//! - [`inspect_crate`]: Read-only Cargo dependency source & symbol inspector (`inspect_crate`).
//! - [`refactor`]: Comment- and string-safe multi-file identifier rename (`refactor_rename`).
//! - [`ast_query`]: AST-aware Rust code query, signature extraction, and validation (`ast_query`).
//! - [`cargo`]: `serde`-parsed `cargo_check`/`clippy`, `cargo_test`, `cargo_fmt`, and `cargo_verify`.
//! - [`image_gen`]: an image drawn into the workspace (`image_gen`), on this machine or in the cloud.
//! - [`data`]: a profile of a workspace CSV or TSV (`csv_profile`).
//! - [`osint`]: what a name publishes about itself (`dns_lookup`, `tls_cert`, `http_headers`).
//! - [`osint_lookup`]: who a name, a network and an address are registered to (`rdap_lookup`,
//!   `cert_history`, `host_profile`).
//! - [`ioc`]: the indicators a text names (`ioc_extract`) and what public sources publish about
//!   one (`ioc_check`).
//! - [`mail`]: what a mail's headers state (`email_headers`).
//! - [`sanctions`]: whether a name is on the OFAC or the UN list (`sanctions_check`).
//! - [`kept`]: a published file kept for a day under the cache, read whole before it is kept.
//! - [`public_record`]: the public record: federal awards, bills, the Government Publishing Office's
//!   documents, CRS reports, a public company's filings and a court case (`contract_lookup`,
//!   `congress_search`, `govinfo_search`, `crs_search`, `edgar_filing`, `case_lookup`).
//! - [`attack`]: MITRE ATT&CK for Enterprise, by ID or by words (`attack_lookup`).
//! - [`advisory`]: what NVD and CISA's known-exploited list publish about a vulnerability
//!   (`advisory_lookup`).
//! - [`country`]: a country's indicators from the World Bank (`country_profile`).
//! - [`datasheet`]: a part's datasheet, read from its first page (`datasheet_lookup`).
//! - [`spc`]: a control chart for one column of a workspace CSV (`spc_chart`).
//! - [`feeds`]: what the aircraft and the vessels around a place broadcast, from ADS-B and
//!   AIS (`flight_track`, `ship_track`).
//! - [`sam`]: SAM.gov's opportunities, registrations and exclusions, each call counted
//!   against a day's (`sam_lookup`).
//! - [`ach`]: the analysis of competing hypotheses in the file (`ach`).
//! - [`search`]: the web through several sources (`web_search`).
//! - [`wayback`]: the Wayback Machine (`wayback_fetch`, `wayback_lookup`).
//! - [`rss`]: the items of a feed, each kept as a source (`feed_read`).
//! - [`watch`]: a feed, a page or a query read again on its own, with what is new kept
//!   (`watch`).
//! - [`library`]: files of the workspace kept as sources (`library_add`, `library_search`) and a
//!   window of a spreadsheet (`xlsx_read`).
//! - [`image_read`]: what a picture of the workspace shows, said by a model that sees.
//! - [`http`], [`xml`] and [`dates`]: what the tools that reach the web share.
//! - `memory::tools`: notes kept from earlier sessions (`recall`, `remember`), in
//!   [`crate::loop_v1::memory`].
//! - `memory::dossier`: the entities a stored source states, and the relations one source
//!   states between them (`dossier_add`, `dossier_link`, `dossier_query`), in
//!   [`crate::loop_v1::memory`].
//! - [`approval`]: what the user has been asked, and their answer, for a call that waits on them.
//! - [`permissions`]: what each tool does, and whether it asks before it runs.

pub(crate) mod ach;
mod advisory;
pub(crate) mod approval;
mod ast_query;
mod attack;
pub(crate) mod cargo;
pub(crate) mod checkpoint;
mod code_context;
mod country;
mod data;
pub(crate) mod data_env;
mod datasheet;
mod dates;
pub(crate) mod delegate;
pub(crate) mod diff;
mod feeds;
mod find_symbol;
pub(crate) mod fs_read;
mod fs_write;
pub(crate) mod grep;
mod host_patch;
mod http;
pub(crate) mod image_gen;
pub(crate) mod image_read;
mod inspect_crate;
mod ioc;
mod kept;
mod library;
mod mail;
mod osint;
mod osint_lookup;
pub(crate) mod outline;
mod pdf;
pub(crate) mod permissions;
mod process_tree;
pub(crate) mod profiles;
mod public_record;
mod refactor;
mod rss;
mod sam;
mod sanctions;
mod search;
pub(crate) mod shell;
mod spc;
#[cfg(test)]
mod tests_workflow;
mod tool_pack;
pub(crate) mod watch;
mod wayback;
mod web;
pub(crate) mod workspace;
mod xml;

/// The date of a count of days, for the memory file's timestamps.
pub(crate) use osint::civil_from_days;

use std::{
	collections::{BTreeMap, BTreeSet},
	sync::LazyLock,
};

use rig::tool::{
	DynamicTool,
	rmcp::McpConnection,
	server::{ToolServer, ToolServerHandle},
};
use tokio::sync::mpsc;

use crate::{
	Result,
	loop_v1::{
		agent::prune::json_serialized_len,
		mcp::{
			McpBootEvent, McpHub, McpServerSpec, catalog_mcp_schema_metrics,
			clear_shared_mcp_catalog, publish_shared_mcp_catalog, root_exposed_mcp_tool_names,
			sanitize_id, select_mcp_tool_names,
		},
		model::ModelSpec,
		swarm::{
			EscalateBlocker, OrchestratorMode, SwarmConfig, orchestrate::SwarmOrchestrate,
		},
	},
};
/// Number of built-in tools mounted in [`ToolRegistry`]. Active model/role schemas are narrower.
pub(crate) const NATIVE_TOOL_COUNT: usize = ROOT_NATIVE_TOOL_NAMES.len();

/// Canonical native tools mounted in the root ToolRegistry in mounting order.
/// Mounting is not exposure: `root_allowed_tool_names_for_model` applies the active profile.
pub(crate) const ROOT_NATIVE_TOOL_NAMES: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
	"inspect_crate",
	"create_directory",
	"write_file",
	"append_file",
	"patch_lines",
	"move_file",
	"delete_file",
	"refactor_rename",
	"ast_query",
	"checkpoint_workspace",
	"find_symbol",
	"delegate_task",
	"swarm_orchestrate",
	"escalate_blocker",
	"cargo_check",
	"cargo_fmt",
	"cargo_test",
	"cargo_verify",
	"workspace_diff",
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
	"pdf_write",
	"shell",
	"image_gen",
];

/// Focused Standard-mode ceiling before applying the model-specific intersection.
const ROOT_STANDARD_TOOL_NAMES: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
	"inspect_crate",
	"write_file",
	"patch_lines",
	"refactor_rename",
	"ast_query",
	"checkpoint_workspace",
	"find_symbol",
	"delegate_task",
	"swarm_orchestrate",
	"cargo_verify",
	"workspace_diff",
	"commit_host_patch",
	"web_fetch",
	"docs_search",
	"csv_profile",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"skill",
	"recall",
	"remember",
	"source_search",
	"source_open",
	"pdf_read",
	"pdf_write",
	"shell",
	"image_gen",
];

/// How many of `names` are native tools. The rest came from MCP servers.
pub(crate) fn native_count(names: &[String]) -> usize {
	names
		.iter()
		.filter(|name| ROOT_NATIVE_TOOL_NAMES.contains(&name.as_str()))
		.count()
}

/// Tools that need a git repository: a worker's worktree, a convoy, a landing. Outside one they
/// are not offered at all.
const GIT_REQUIRED_TOOL_NAMES: &[&str] =
	&["delegate_task", "swarm_orchestrate", "commit_host_patch"];

/// Exact native allowlist enforced on every completion turn when `OrchestratorMode::Mayor` is active.
pub(crate) const MAYOR_NATIVE_TOOL_NAMES: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"grep",
	"find_symbol",
	"ast_query",
	"inspect_crate",
	"workspace_diff",
	"checkpoint_workspace",
	"delegate_task",
	"swarm_orchestrate",
	"escalate_blocker",
	"web_fetch",
	"docs_search",
	"csv_profile",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"skill",
	"recall",
	"remember",
	"pdf_read",
];

static NATIVE_TOOL_SCHEMA_BYTES: LazyLock<BTreeMap<&'static str, usize>> =
	LazyLock::new(|| {
		let mut m = BTreeMap::new();
		m.insert(
			"read_directory",
			json_serialized_len(&rig::tool::tool_definition(&fs_read::ReadDirectory)),
		);
		m.insert(
			"read_file",
			json_serialized_len(&rig::tool::tool_definition(&fs_read::ReadFile)),
		);
		m.insert(
			"file_outline",
			json_serialized_len(&rig::tool::tool_definition(&outline::FileOutline)),
		);
		m.insert(
			"code_context",
			json_serialized_len(&rig::tool::tool_definition(&code_context::CodeContext)),
		);
		m.insert(
			"grep",
			json_serialized_len(&rig::tool::tool_definition(&grep::Grep)),
		);
		m.insert(
			"inspect_crate",
			json_serialized_len(&rig::tool::tool_definition(&inspect_crate::InspectCrate)),
		);
		m.insert(
			"create_directory",
			json_serialized_len(&rig::tool::tool_definition(&fs_write::CreateDirectory)),
		);
		m.insert(
			"write_file",
			json_serialized_len(&rig::tool::tool_definition(&fs_write::WriteFile)),
		);
		m.insert(
			"append_file",
			json_serialized_len(&rig::tool::tool_definition(&fs_write::AppendFile)),
		);
		m.insert(
			"patch_lines",
			json_serialized_len(&rig::tool::tool_definition(&fs_write::PatchLines)),
		);
		m.insert(
			"move_file",
			json_serialized_len(&rig::tool::tool_definition(&fs_write::MoveFile)),
		);
		m.insert(
			"delete_file",
			json_serialized_len(&rig::tool::tool_definition(&fs_write::DeleteFile)),
		);
		m.insert(
			"refactor_rename",
			json_serialized_len(&rig::tool::tool_definition(&refactor::RefactorRename)),
		);
		m.insert(
			"ast_query",
			json_serialized_len(&rig::tool::tool_definition(&ast_query::AstQuery)),
		);
		m.insert(
			"checkpoint_workspace",
			json_serialized_len(&rig::tool::tool_definition(
				&checkpoint::CheckpointWorkspace,
			)),
		);
		m.insert(
			"find_symbol",
			json_serialized_len(&rig::tool::tool_definition(&find_symbol::FindSymbol)),
		);
		m.insert(
			"delegate_task",
			json_serialized_len(&rig::tool::tool_definition(&delegate::DelegateTask)),
		);
		m.insert(
			"swarm_orchestrate",
			json_serialized_len(&rig::tool::tool_definition(&SwarmOrchestrate)),
		);
		m.insert(
			"cargo_check",
			json_serialized_len(&rig::tool::tool_definition(&cargo::CargoCheck)),
		);
		m.insert(
			"cargo_fmt",
			json_serialized_len(&rig::tool::tool_definition(&cargo::CargoFmt)),
		);
		m.insert(
			"cargo_test",
			json_serialized_len(&rig::tool::tool_definition(&cargo::CargoTest)),
		);
		m.insert(
			"cargo_verify",
			json_serialized_len(&rig::tool::tool_definition(&cargo::CargoVerify)),
		);
		m.insert(
			"workspace_diff",
			json_serialized_len(&rig::tool::tool_definition(&diff::WorkspaceDiff)),
		);
		m.insert(
			"commit_host_patch",
			json_serialized_len(&rig::tool::tool_definition(&host_patch::CommitHostPatch)),
		);
		m.insert(
			"web_fetch",
			json_serialized_len(&rig::tool::tool_definition(&web::WebFetch)),
		);
		m.insert(
			"docs_search",
			json_serialized_len(&rig::tool::tool_definition(&web::DocsSearch)),
		);
		m.insert(
			"csv_profile",
			json_serialized_len(&rig::tool::tool_definition(&data::CsvProfile)),
		);
		m.insert(
			"dns_lookup",
			json_serialized_len(&rig::tool::tool_definition(&osint::DnsLookup)),
		);
		m.insert(
			"tls_cert",
			json_serialized_len(&rig::tool::tool_definition(&osint::TlsCert)),
		);
		m.insert(
			"http_headers",
			json_serialized_len(&rig::tool::tool_definition(&osint::HttpHeaders)),
		);
		m.insert(
			"rdap_lookup",
			json_serialized_len(&rig::tool::tool_definition(&osint_lookup::RdapLookup)),
		);
		m.insert(
			"cert_history",
			json_serialized_len(&rig::tool::tool_definition(&osint_lookup::CertHistory)),
		);
		m.insert(
			"host_profile",
			json_serialized_len(&rig::tool::tool_definition(&osint_lookup::HostProfile)),
		);
		m.insert(
			"ioc_extract",
			json_serialized_len(&rig::tool::tool_definition(&ioc::IocExtract)),
		);
		m.insert(
			"ioc_check",
			json_serialized_len(&rig::tool::tool_definition(&ioc::IocCheck)),
		);
		m.insert(
			"email_headers",
			json_serialized_len(&rig::tool::tool_definition(&mail::EmailHeaders)),
		);
		m.insert(
			"sanctions_check",
			json_serialized_len(&rig::tool::tool_definition(&sanctions::SanctionsCheck)),
		);
		m.insert(
			"contract_lookup",
			json_serialized_len(&rig::tool::tool_definition(&public_record::ContractLookup)),
		);
		m.insert(
			"congress_search",
			json_serialized_len(&rig::tool::tool_definition(&public_record::CongressSearch)),
		);
		m.insert(
			"govinfo_search",
			json_serialized_len(&rig::tool::tool_definition(&public_record::GovinfoSearch)),
		);
		m.insert(
			"crs_search",
			json_serialized_len(&rig::tool::tool_definition(&public_record::CrsSearch)),
		);
		m.insert(
			"attack_lookup",
			json_serialized_len(&rig::tool::tool_definition(&attack::AttackLookup)),
		);
		m.insert(
			"advisory_lookup",
			json_serialized_len(&rig::tool::tool_definition(&advisory::AdvisoryLookup)),
		);
		m.insert(
			"case_lookup",
			json_serialized_len(&rig::tool::tool_definition(&public_record::CaseLookup)),
		);
		m.insert(
			"country_profile",
			json_serialized_len(&rig::tool::tool_definition(&country::CountryProfile)),
		);
		m.insert(
			"datasheet_lookup",
			json_serialized_len(&rig::tool::tool_definition(&datasheet::DatasheetLookup)),
		);
		m.insert(
			"edgar_filing",
			json_serialized_len(&rig::tool::tool_definition(&public_record::EdgarFiling)),
		);
		m.insert(
			"spc_chart",
			json_serialized_len(&rig::tool::tool_definition(&spc::SpcChart)),
		);
		m.insert(
			"flight_track",
			json_serialized_len(&rig::tool::tool_definition(&feeds::FlightTrack)),
		);
		m.insert(
			"ship_track",
			json_serialized_len(&rig::tool::tool_definition(&feeds::ShipTrack)),
		);
		m.insert(
			"sam_lookup",
			json_serialized_len(&rig::tool::tool_definition(&sam::SamLookup)),
		);
		m.insert(
			"skill",
			json_serialized_len(&rig::tool::tool_definition(
				&crate::loop_v1::skills::SkillTool,
			)),
		);
		m.insert(
			"recall",
			json_serialized_len(&rig::tool::tool_definition(&crate::loop_v1::memory::Recall)),
		);
		m.insert(
			"remember",
			json_serialized_len(&rig::tool::tool_definition(
				&crate::loop_v1::memory::Remember,
			)),
		);
		m.insert(
			"source_search",
			json_serialized_len(&rig::tool::tool_definition(
				&crate::loop_v1::memory::SourceSearch,
			)),
		);
		m.insert(
			"source_open",
			json_serialized_len(&rig::tool::tool_definition(
				&crate::loop_v1::memory::SourceOpen,
			)),
		);
		m.insert(
			"ach",
			json_serialized_len(&rig::tool::tool_definition(&ach::Ach)),
		);
		m.insert(
			"dossier_add",
			json_serialized_len(&rig::tool::tool_definition(
				&crate::loop_v1::memory::DossierAdd,
			)),
		);
		m.insert(
			"dossier_link",
			json_serialized_len(&rig::tool::tool_definition(
				&crate::loop_v1::memory::DossierLink,
			)),
		);
		m.insert(
			"dossier_query",
			json_serialized_len(&rig::tool::tool_definition(
				&crate::loop_v1::memory::DossierQuery,
			)),
		);
		m.insert(
			"web_search",
			json_serialized_len(&rig::tool::tool_definition(&search::WebSearch)),
		);
		m.insert(
			"wayback_fetch",
			json_serialized_len(&rig::tool::tool_definition(&wayback::WaybackFetch)),
		);
		m.insert(
			"wayback_lookup",
			json_serialized_len(&rig::tool::tool_definition(&wayback::WaybackLookup)),
		);
		m.insert(
			"feed_read",
			json_serialized_len(&rig::tool::tool_definition(&rss::FeedRead)),
		);
		m.insert(
			"watch",
			json_serialized_len(&rig::tool::tool_definition(&watch::WatchTool)),
		);
		m.insert(
			"library_search",
			json_serialized_len(&rig::tool::tool_definition(&library::LibrarySearch)),
		);
		m.insert(
			"library_add",
			json_serialized_len(&rig::tool::tool_definition(&library::LibraryAdd)),
		);
		m.insert(
			"xlsx_read",
			json_serialized_len(&rig::tool::tool_definition(&library::XlsxRead)),
		);
		m.insert(
			"pdf_read",
			json_serialized_len(&rig::tool::tool_definition(&pdf::PdfRead)),
		);
		m.insert(
			"image_read",
			json_serialized_len(&rig::tool::tool_definition(&image_read::ImageRead)),
		);
		m.insert(
			"pdf_write",
			json_serialized_len(&rig::tool::tool_definition(&pdf::PdfWrite)),
		);
		m.insert(
			"shell",
			json_serialized_len(&rig::tool::tool_definition(&shell::Shell)),
		);
		m.insert(
			"escalate_blocker",
			json_serialized_len(&rig::tool::tool_definition(&EscalateBlocker)),
		);
		m
	});

/// Look up precomputed wire schema bytes for a native tool.
pub(crate) fn native_tool_schema_bytes(name: &str) -> Option<usize> {
	NATIVE_TOOL_SCHEMA_BYTES.get(name).copied()
}

/// Breakdown of wire schema sizes and estimated tokens for active tools.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ToolSchemaCostEstimate {
	pub native_active_count: usize,
	pub native_schema_bytes: usize,
	pub native_schema_tokens: usize,
	pub mcp_active_count: usize,
	pub mcp_withheld_count: usize,
	pub mcp_schema_bytes: usize,
	pub mcp_schema_tokens: usize,
	pub total_active_count: usize,
	pub total_schema_bytes: usize,
	pub total_schema_tokens: usize,
}

/// Compute schema bytes and estimated tokens across native and catalog tools.
pub(crate) fn estimate_active_tools_schema_cost(
	active_tools: &[String],
) -> ToolSchemaCostEstimate {
	let active_set: BTreeSet<&str> = active_tools.iter().map(String::as_str).collect();
	let mut native_active_count = 0;
	let mut native_schema_bytes = 0;

	for tool_name in active_tools {
		if let Some(bytes) = native_tool_schema_bytes(tool_name) {
			native_active_count += 1;
			native_schema_bytes += bytes;
		}
	}

	let mcp_metrics = catalog_mcp_schema_metrics();
	let mut mcp_active_count = 0;
	let mut mcp_withheld_count = 0;
	let mut mcp_schema_bytes = 0;

	for (tool_name, bytes) in &mcp_metrics {
		if active_set.contains(tool_name.as_str()) {
			mcp_active_count += 1;
			mcp_schema_bytes += *bytes;
		} else {
			mcp_withheld_count += 1;
		}
	}

	let native_schema_tokens = native_schema_bytes / 4;
	let mcp_schema_tokens = mcp_schema_bytes / 4;
	let total_active_count = native_active_count + mcp_active_count;
	let total_schema_bytes = native_schema_bytes + mcp_schema_bytes;
	let total_schema_tokens = native_schema_tokens + mcp_schema_tokens;

	ToolSchemaCostEstimate {
		native_active_count,
		native_schema_bytes,
		native_schema_tokens,
		mcp_active_count,
		mcp_withheld_count,
		mcp_schema_bytes,
		mcp_schema_tokens,
		total_active_count,
		total_schema_bytes,
		total_schema_tokens,
	}
}

/// Effective root tool catalog: native tools plus the root MCP exposure allowlist.
#[cfg(test)]
pub(crate) fn root_allowed_tool_names(
	mode: OrchestratorMode,
	swarm: &SwarmConfig,
	root_mcp: &[String],
) -> Vec<String> {
	root_allowed_tool_names_for_model(mode, swarm, root_mcp, &ModelSpec::Kimi)
}

pub(crate) fn root_allowed_tool_names_for_model(
	mode: OrchestratorMode,
	swarm: &SwarmConfig,
	root_mcp: &[String],
	model: &ModelSpec,
) -> Vec<String> {
	let git = crate::loop_v1::swarm::worktree::workspace_is_git_repo();
	let images = crate::loop_v1::image::available();
	root_tools(mode, swarm, root_mcp, model, git, images)
}

/// The same, with both questions answered: whether the workspace is a git repository decides
/// if the tools that need one are on the list, and whether anything here can draw an image
/// decides if `image_gen` is.
pub(crate) fn root_tools(
	mode: OrchestratorMode,
	swarm: &SwarmConfig,
	root_mcp: &[String],
	model: &ModelSpec,
	git: bool,
	images: bool,
) -> Vec<String> {
	let model_ceiling = profiles::model_tool_ceiling(model);
	let mut tools = Vec::new();
	match mode {
		OrchestratorMode::Standard => {
			tools.extend(
				ROOT_STANDARD_TOOL_NAMES
					.iter()
					.filter(|name| model_ceiling.contains(name))
					.map(|name| (*name).to_string()),
			);
			for name in root_exposed_mcp_tool_names(root_mcp) {
				if !tools.contains(&name) {
					tools.push(name);
				}
			}
		}
		OrchestratorMode::Mayor => {
			let selected_mcp = select_mcp_tool_names(root_mcp);
			for name in crate::loop_v1::swarm::mayor_allowed_tool_names(swarm) {
				let native = MAYOR_NATIVE_TOOL_NAMES.contains(&name.as_str());
				if native {
					if model_ceiling.contains(&name.as_str()) {
						tools.push(name);
					}
				} else if root_mcp.is_empty() || selected_mcp.contains(&name) {
					tools.push(name);
				}
			}
		}
	}
	if !git {
		tools.retain(|name| !GIT_REQUIRED_TOOL_NAMES.contains(&name.as_str()));
	}
	// With nothing to draw with anywhere, the tool would only fail.
	if !images {
		tools.retain(|name| name != "image_gen");
	}
	tools
}

/// Short workspace directory label for UI banners.
pub(crate) fn workspace_display_name() -> String {
	workspace::WORKSPACE_ROOT
		.file_name()
		.and_then(|n| n.to_str())
		.map(str::to_string)
		.unwrap_or_else(|| workspace::WORKSPACE_ROOT.display().to_string())
}

/// Count of modified build files currently awaiting `cargo_check` + `cargo_test` verification.
pub(crate) fn workspace_unverified_count() -> usize {
	workspace::WORKSPACE_VERIFY.unverified_count()
}

/// Snapshot `(dirty_files, check_passed, test_passed)` if build verification is pending.
pub(crate) fn workspace_pending_verification() -> Option<(Vec<String>, bool, bool)> {
	workspace::WORKSPACE_VERIFY.pending_summary()
}

/// Owns the running [`ToolServerHandle`] along with active external MCP child connections.
pub struct ToolRegistry {
	pub server: ToolServerHandle,
	/// Connected `(server_name, tool_count)` MCP servers.
	pub mcp_connected: Vec<(String, usize)>,
	pub warnings: Vec<String>,
	/// Retains active MCP child-process connections for the lifetime of the registry.
	clients: BTreeMap<String, McpConnection>,
	mcp_specs: Vec<McpServerSpec>,
	mcp_tools_by_server: BTreeMap<String, Vec<DynamicTool>>,
}

fn root_tool_server(tools: Vec<DynamicTool>) -> ToolServerHandle {
	ToolServer::new()
		.dynamic_tools(tools)
		.tool(fs_read::ReadDirectory)
		.tool(fs_read::ReadFile)
		.tool(outline::FileOutline)
		.tool(code_context::CodeContext)
		.tool(grep::Grep)
		.tool(inspect_crate::InspectCrate)
		.tool(fs_write::CreateDirectory)
		.tool(fs_write::WriteFile)
		.tool(fs_write::AppendFile)
		.tool(fs_write::PatchLines)
		.tool(fs_write::MoveFile)
		.tool(fs_write::DeleteFile)
		.tool(refactor::RefactorRename)
		.tool(ast_query::AstQuery)
		.tool(checkpoint::CheckpointWorkspace)
		.tool(find_symbol::FindSymbol)
		.tool(delegate::DelegateTask)
		.tool(SwarmOrchestrate)
		.tool(EscalateBlocker)
		.tool(cargo::CargoCheck)
		.tool(cargo::CargoFmt)
		.tool(cargo::CargoTest)
		.tool(cargo::CargoVerify)
		.tool(diff::WorkspaceDiff)
		.tool(host_patch::CommitHostPatch)
		.tool(web::WebFetch)
		.tool(web::DocsSearch)
		.tool(data::CsvProfile)
		.tool(osint::DnsLookup)
		.tool(osint::TlsCert)
		.tool(osint::HttpHeaders)
		.tool(osint_lookup::RdapLookup)
		.tool(osint_lookup::CertHistory)
		.tool(osint_lookup::HostProfile)
		.tool(ioc::IocExtract)
		.tool(ioc::IocCheck)
		.tool(mail::EmailHeaders)
		.tool(sanctions::SanctionsCheck)
		.tool(public_record::ContractLookup)
		.tool(public_record::CongressSearch)
		.tool(public_record::GovinfoSearch)
		.tool(public_record::CrsSearch)
		.tool(attack::AttackLookup)
		.tool(advisory::AdvisoryLookup)
		.tool(public_record::CaseLookup)
		.tool(country::CountryProfile)
		.tool(datasheet::DatasheetLookup)
		.tool(public_record::EdgarFiling)
		.tool(spc::SpcChart)
		.tool(feeds::FlightTrack)
		.tool(feeds::ShipTrack)
		.tool(sam::SamLookup)
		.tool(crate::loop_v1::skills::SkillTool)
		.tool(crate::loop_v1::memory::Recall)
		.tool(crate::loop_v1::memory::Remember)
		.tool(crate::loop_v1::memory::SourceSearch)
		.tool(crate::loop_v1::memory::SourceOpen)
		.tool(ach::Ach)
		.tool(crate::loop_v1::memory::DossierAdd)
		.tool(crate::loop_v1::memory::DossierLink)
		.tool(crate::loop_v1::memory::DossierQuery)
		.tool(search::WebSearch)
		.tool(wayback::WaybackFetch)
		.tool(wayback::WaybackLookup)
		.tool(rss::FeedRead)
		.tool(watch::WatchTool)
		.tool(library::LibrarySearch)
		.tool(library::LibraryAdd)
		.tool(library::XlsxRead)
		.tool(pdf::PdfRead)
		.tool(image_read::ImageRead)
		.tool(pdf::PdfWrite)
		.tool(shell::Shell)
		.tool(image_gen::ImageGen)
		.run()
}

#[derive(Debug)]
pub(crate) struct McpDiscoverySummary {
	pub attempted: usize,
	pub connected: usize,
	pub tools: usize,
}

/// What [`ToolRegistry::forget_mcp`] did.
#[derive(Debug)]
pub(crate) struct McpOffSummary {
	pub stopped: Vec<String>,
	pub stalled: Vec<String>,
}

impl ToolRegistry {
	/// Connect `mcp_specs` concurrently (streaming optional boot events) and mount all tools.
	pub async fn new_with_progress(
		mcp_specs: &[McpServerSpec],
		progress_tx: Option<mpsc::UnboundedSender<McpBootEvent>>,
	) -> Result<Self> {
		let McpHub {
			tools,
			tools_by_server,
			connected,
			warnings,
			clients,
			..
		} = McpHub::connect(mcp_specs, progress_tx).await;
		let server = root_tool_server(tools);

		Ok(Self {
			server,
			mcp_connected: connected,
			warnings,
			clients,
			mcp_specs: mcp_specs.to_vec(),
			mcp_tools_by_server: tools_by_server,
		})
	}
	/// Construct the native-only registry for lazy MCP mode without spawning any process.
	pub fn new_lazy(mcp_specs: &[McpServerSpec]) -> Self {
		clear_shared_mcp_catalog();
		Self {
			server: root_tool_server(Vec::new()),
			mcp_connected: Vec::new(),
			warnings: Vec::new(),
			clients: BTreeMap::new(),
			mcp_specs: mcp_specs.to_vec(),
			mcp_tools_by_server: BTreeMap::new(),
		}
	}

	/// Discover configured servers incrementally. Existing connections are reused and failed
	/// servers remain retryable. No schemas are published until the full merged catalog is ready.
	pub async fn discover_mcp(&mut self, target: &str) -> Result<McpDiscoverySummary> {
		let target = target.trim();
		let all = target.is_empty() || matches!(target, "*" | "all");
		let target_id = sanitize_id(target);
		let matches = |spec: &McpServerSpec| all || sanitize_id(&spec.name) == target_id;
		if !all && !self.mcp_specs.iter().any(&matches) {
			return Err(format!(
				"unknown MCP server '{target}'; use /mcp discover * or check mcp_servers configuration"
			)
			.into());
		}

		let selected = self
			.mcp_specs
			.iter()
			.filter(|spec| matches(spec))
			.filter(|spec| !spec.disabled)
			.filter(|spec| {
				!self
					.mcp_tools_by_server
					.contains_key(&sanitize_id(&spec.name))
			})
			.cloned()
			.collect::<Vec<_>>();
		let attempted = selected.len();
		let McpHub {
			connected,
			warnings,
			clients,
			tools_by_server,
			..
		} = McpHub::connect_unpublished(&selected).await;
		self.mcp_connected.extend(connected);
		self.mcp_connected.sort_by(|(a, _), (b, _)| a.cmp(b));
		self.mcp_connected.dedup_by(|a, b| a.0 == b.0);
		self.warnings.extend(warnings);
		self.clients.extend(clients);
		self.mcp_tools_by_server.extend(tools_by_server);
		publish_shared_mcp_catalog(&self.mcp_tools_by_server);

		Ok(McpDiscoverySummary {
			attempted,
			connected: self.mcp_connected.len(),
			tools: self.mcp_tools_by_server.values().map(Vec::len).sum(),
		})
	}

	/// Configured servers that are not connected right now, by name, sorted.
	pub fn mcp_stopped(&self) -> Vec<String> {
		let mut names = self
			.mcp_specs
			.iter()
			.filter(|spec| !spec.disabled)
			.filter(|spec| {
				!self
					.mcp_connected
					.iter()
					.any(|(name, _)| sanitize_id(name) == sanitize_id(&spec.name))
			})
			.map(|spec| spec.name.to_string())
			.collect::<Vec<_>>();
		names.sort();
		names.dedup();
		names
	}

	/// Disconnect `target` servers and drop their tools. A later [`Self::discover_mcp`] brings
	/// them back. Nothing waits on an unresponsive child: it is reported instead.
	pub async fn forget_mcp(&mut self, target: &str) -> Result<McpOffSummary> {
		let target = target.trim();
		let all = target.is_empty() || matches!(target, "*" | "all");
		let target_id = sanitize_id(target);
		let stops = |name: &str| all || sanitize_id(name) == target_id;
		if !self.mcp_connected.iter().any(|(name, _)| stops(name)) {
			return Err(format!("MCP server '{target}' is not connected").into());
		}

		let stopped = self
			.mcp_connected
			.iter()
			.filter(|(name, _)| stops(name))
			.map(|(name, _)| name.clone())
			.collect::<Vec<_>>();
		let ids: BTreeSet<String> = stopped.iter().map(|name| sanitize_id(name)).collect();
		let (gone, kept) = std::mem::take(&mut self.clients)
			.into_iter()
			.partition(|(id, _)| ids.contains(id));
		self.clients = kept;
		self.mcp_tools_by_server.retain(|id, _| !ids.contains(id));
		self.mcp_connected
			.retain(|(name, _)| !ids.contains(&sanitize_id(name)));
		publish_shared_mcp_catalog(&self.mcp_tools_by_server);

		Ok(McpOffSummary {
			stopped,
			stalled: McpHub::shutdown_clients(gone).await,
		})
	}

	/// Rebuild root schemas from the latest discovered catalog at a turn boundary.
	pub fn rebuild_root_server(&mut self) {
		let tools = self
			.mcp_tools_by_server
			.values()
			.flatten()
			.cloned()
			.collect();
		self.server = root_tool_server(tools);
	}

	/// Names visible to the root model after mode and model ceilings are applied.
	pub fn active_tool_names(&self, model: &ModelSpec) -> Vec<String> {
		let swarm = crate::loop_v1::swarm::swarm_config_snapshot();
		let mcp = crate::loop_v1::mcp::root_mcp_exposure();
		root_allowed_tool_names_for_model(swarm.mode, &swarm, &mcp, model)
	}

	/// Gracefully close all connected MCP child servers with a bounded concurrent deadline.
	pub async fn shutdown(&mut self) -> Vec<String> {
		let stalled = McpHub::shutdown_clients(std::mem::take(&mut self.clients)).await;
		self.mcp_connected.clear();
		self.mcp_tools_by_server.clear();
		clear_shared_mcp_catalog();
		stalled
	}
}

#[cfg(test)]
/// Construct a role-scoped, recursion-free [`ToolServerHandle`] for child subagents.
///
/// Routing is driven by [`SwarmRole`] predicates so canonical names and every
/// alias share the same tool sandbox. The caller's task-local swarm depth and
/// frozen launch envelope both participate in the gate: a lead at `depth ==
/// max_depth`, or a lead whose envelope forbids delegation, is demoted to the
/// read-only research sandbox (with escalation). Root/Mayor calls have no task
/// context and stay allowed.
pub(crate) fn build_subagent_tool_server(role: &str) -> ToolServerHandle {
	let Some(ctx) = workspace::current_task_context() else {
		return build_subagent_tool_server_at(role, 0, 1);
	};
	let may_delegate = ctx.autonomy.is_none_or(|envelope| envelope.may_delegate);
	let request = tool_pack::ToolPackRequest::new(role, ctx.depth, ctx.max_depth)
		.with_may_delegate(may_delegate);
	tool_pack::compile(&request).build_server()
}

#[cfg(test)]
/// Build the child tool sandbox for an explicit `(depth, max_depth)` pair.
///
/// The depth policy lives in the deterministic compiler, so both the
/// task-local wrapper and tests assert the same routing rules without
/// depending on ambient task state. Kept as a legacy compatibility wrapper:
/// callers without a task context keep the default delegation policy.
pub(crate) fn build_subagent_tool_server_at(
	role: &str,
	depth: usize,
	max_depth: usize,
) -> ToolServerHandle {
	let request = tool_pack::ToolPackRequest::new(role, depth, max_depth);
	tool_pack::compile(&request).build_server()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::mcp::DEFAULT_MCP_SERVERS;

	fn tool_names(role: &str) -> Vec<String> {
		build_subagent_tool_server(role)
			.snapshot()
			.names()
			.map(str::to_string)
			.collect()
	}

	fn tool_names_at(role: &str, depth: usize, max_depth: usize) -> Vec<String> {
		build_subagent_tool_server_at(role, depth, max_depth)
			.snapshot()
			.names()
			.map(str::to_string)
			.collect()
	}

	#[test]
	fn outside_a_git_repository_nothing_that_needs_git_is_offered() {
		let kimi = ModelSpec::Kimi;
		let swarm = SwarmConfig::default();
		for mode in [OrchestratorMode::Standard, OrchestratorMode::Mayor] {
			let with_git = root_tools(mode, &swarm, &[], &kimi, true, true);
			let without = root_tools(mode, &swarm, &[], &kimi, false, true);
			let needed: Vec<&str> = GIT_REQUIRED_TOOL_NAMES
				.iter()
				.copied()
				.filter(|name| with_git.iter().any(|tool| tool == name))
				.collect();
			assert!(!needed.is_empty());
			for name in &needed {
				assert!(!without.iter().any(|tool| tool == name), "{mode:?} {name}");
			}
			// Nothing else goes with them.
			assert_eq!(with_git.len() - without.len(), needed.len());
			assert!(without.iter().any(|tool| tool == "read_file"));
		}
		// The model on this machine has its seven tools either way.
		let local = root_tools(
			OrchestratorMode::Standard,
			&swarm,
			&[],
			&ModelSpec::Local,
			true,
			true,
		);
		assert_eq!(local.len(), 7);
		assert_eq!(
			local,
			root_tools(
				OrchestratorMode::Standard,
				&swarm,
				&[],
				&ModelSpec::Local,
				false,
				true
			)
		);
		// On a machine with no build of the image engine and no cloud model, six: the tool
		// would only fail, so it is not offered.
		let none = root_tools(
			OrchestratorMode::Standard,
			&swarm,
			&[],
			&ModelSpec::Local,
			true,
			false,
		);
		assert_eq!(none.len(), 6);
		assert!(!none.iter().any(|tool| tool == "image_gen"));
	}

	#[test]
	fn commit_host_patch_is_root_only_and_counted() {
		let root_names: Vec<String> = root_tool_server(Vec::new())
			.snapshot()
			.names()
			.map(str::to_string)
			.collect();
		assert_eq!(ROOT_NATIVE_TOOL_NAMES.len(), NATIVE_TOOL_COUNT);
		assert_eq!(root_names.len(), NATIVE_TOOL_COUNT);
		assert!(root_names.iter().any(|name| name == "commit_host_patch"));
		assert!(
			native_tool_schema_bytes("commit_host_patch").is_some_and(|bytes| bytes < 4000)
		);

		let standard =
			root_allowed_tool_names(OrchestratorMode::Standard, &SwarmConfig::default(), &[]);
		assert!(standard.iter().any(|name| name == "commit_host_patch"));

		let mayor =
			root_allowed_tool_names(OrchestratorMode::Mayor, &SwarmConfig::default(), &[]);
		assert!(!mayor.iter().any(|name| name == "commit_host_patch"));
		assert!(!MAYOR_NATIVE_TOOL_NAMES.contains(&"commit_host_patch"));

		for role in std::iter::once("engineer").chain(
			crate::loop_v1::swarm::role_launch::CANONICAL_ROLE_NAMES
				.iter()
				.copied(),
		) {
			assert!(
				!tool_names(role)
					.iter()
					.any(|name| name == "commit_host_patch"),
				"{role} must not receive host commit tool"
			);
		}
	}

	#[test]
	fn engineer_aliases_and_canonical_polecat_get_write_tools() {
		for role in ["engineer", " ENGINEER ", "worker", "impl", "polecat"] {
			let names = tool_names(role);
			for write_tool in [
				"write_file",
				"patch_lines",
				"refactor_rename",
				"cargo_verify",
				"workspace_diff",
			] {
				assert!(
					names.iter().any(|n| n == write_tool),
					"{role} missing {write_tool}"
				);
			}
			assert!(!names.iter().any(|n| n == "delegate_task"));
			assert!(!names.iter().any(|n| n == "swarm_orchestrate"));
		}
	}

	#[test]
	fn lead_roles_get_lead_orchestration_tools() {
		for role in ["convoy_lead", "rig_lead", "lead", "architect"] {
			let names = tool_names(role);
			for lead_tool in ["delegate_task", "swarm_orchestrate", "read_file"] {
				assert!(
					names.iter().any(|n| n == lead_tool),
					"{role} missing {lead_tool}"
				);
			}
			assert!(!names.iter().any(|n| n == "write_file"));
			assert!(!names.iter().any(|n| n == "patch_lines"));
		}
	}

	#[test]
	fn research_stays_read_only() {
		let names = tool_names("research");
		for read_tool in [
			"read_file",
			"code_context",
			"read_directory",
			"grep",
			"find_symbol",
			"pdf_read",
		] {
			assert!(
				names.iter().any(|n| n == read_tool),
				"research missing {read_tool}"
			);
		}
		for forbidden in [
			"write_file",
			"patch_lines",
			"delegate_task",
			"swarm_orchestrate",
		] {
			assert!(
				!names.iter().any(|n| n == forbidden),
				"research got {forbidden}"
			);
		}
	}
	/// Worker escalation is mounted on every child sandbox, never on the host server.
	#[test]
	fn all_swarm_worker_roles_get_escalate_blocker() {
		for role in std::iter::once("engineer").chain(
			crate::loop_v1::swarm::role_launch::CANONICAL_ROLE_NAMES
				.iter()
				.copied(),
		) {
			let names = tool_names(role);
			assert!(
				names.iter().any(|n| n == "escalate_blocker"),
				"{role} missing escalate_blocker"
			);
		}
	}

	#[test]
	fn max_depth_leads_lose_delegation_and_get_research_sandbox() {
		for role in [
			"rig_lead",
			"rig-lead",
			"epic_lead",
			"architect",
			"convoy_lead",
			"convoy-lead",
			"lead",
			"planner",
		] {
			let names = tool_names_at(role, 4, 4);
			for forbidden in [
				"delegate_task",
				"swarm_orchestrate",
				"write_file",
				"patch_lines",
				"cargo_verify",
			] {
				assert!(
					!names.iter().any(|n| n == forbidden),
					"max-depth {role} must not receive {forbidden}"
				);
			}
			for required in [
				"read_file",
				"read_directory",
				"grep",
				"find_symbol",
				"pdf_read",
				"escalate_blocker",
			] {
				assert!(
					names.iter().any(|n| n == required),
					"max-depth {role} missing {required}"
				);
			}
		}
	}

	#[test]
	fn below_depth_leads_keep_orchestration_tools() {
		for role in ["rig_lead", "architect", "convoy_lead", "lead"] {
			let names = tool_names_at(role, 3, 4);
			for required in ["delegate_task", "swarm_orchestrate", "read_file"] {
				assert!(
					names.iter().any(|n| n == required),
					"below-depth {role} missing {required}"
				);
			}
		}
	}

	#[test]
	fn max_depth_demotion_does_not_take_write_tools_from_polecats() {
		for role in ["polecat", "engineer", "worker", "impl"] {
			let names = tool_names_at(role, 4, 4);
			for required in ["write_file", "patch_lines", "cargo_verify"] {
				assert!(
					names.iter().any(|n| n == required),
					"max-depth {role} missing {required}"
				);
			}
		}
		let research = tool_names_at("research", 4, 4);
		for forbidden in ["write_file", "patch_lines", "delegate_task"] {
			assert!(
				!research.iter().any(|n| n == forbidden),
				"max-depth research got {forbidden}"
			);
		}
	}

	#[tokio::test]
	async fn task_local_depth_drives_registry_gate() {
		let maxed = workspace::with_task_workspace(
			workspace::SwarmTaskContext::new_root(4, 4),
			async { tool_names("rig_lead") },
		)
		.await;
		assert!(!maxed.iter().any(|n| n == "delegate_task"));
		assert!(!maxed.iter().any(|n| n == "swarm_orchestrate"));
		assert!(maxed.iter().any(|n| n == "escalate_blocker"));

		let below = workspace::with_task_workspace(
			workspace::SwarmTaskContext::new_root(3, 4),
			async { tool_names("rig_lead") },
		)
		.await;
		assert!(below.iter().any(|n| n == "delegate_task"));
	}

	#[tokio::test]
	async fn task_local_autonomy_drives_registry_gate() {
		use crate::loop_v1::swarm::contract::AutonomyEnvelope;

		let no_delegate = AutonomyEnvelope {
			may_delegate: false,
			..AutonomyEnvelope::default()
		};
		let forbidding = workspace::with_task_workspace(
			workspace::SwarmTaskContext::new_root(1, 4).with_autonomy(no_delegate),
			async { tool_names("convoy_lead") },
		)
		.await;
		for forbidden in ["delegate_task", "swarm_orchestrate", "write_file"] {
			assert!(
				!forbidding.iter().any(|name| name == forbidden),
				"non-delegating lead still got {forbidden}"
			);
		}
		for required in ["read_file", "read_directory", "grep", "escalate_blocker"] {
			assert!(
				forbidding.iter().any(|name| name == required),
				"missing {required}"
			);
		}

		// No envelope means legacy behavior: a lead below the depth ceiling can delegate.
		let legacy = workspace::with_task_workspace(
			workspace::SwarmTaskContext::new_root(1, 4),
			async { tool_names("convoy_lead") },
		)
		.await;
		assert!(legacy.iter().any(|name| name == "delegate_task"));
	}

	#[tokio::test]
	async fn lazy_mcp_defers_spawn_and_discovers_failures_on_demand() {
		let specs = vec![McpServerSpec::new_static(
			"lazy_missing",
			"refinery-definitely-missing-mcp-command --serve",
		)];
		let mut registry = ToolRegistry::new_lazy(&specs);
		assert!(registry.warnings.is_empty());
		assert!(registry.mcp_connected.is_empty());
		assert_eq!(
			registry.server.snapshot().names().count(),
			ROOT_NATIVE_TOOL_NAMES.len(),
		);

		let summary = registry.discover_mcp("*").await.unwrap();
		assert_eq!(summary.attempted, 1);
		assert_eq!(summary.connected, 0);
		assert_eq!(summary.tools, 0);
		assert_eq!(registry.warnings.len(), 1);
		assert!(registry.warnings[0].contains("lazy_missing"));
		assert!(registry.discover_mcp("unknown").await.is_err());
		// A server that never came up is listed as off, and cannot be switched off again.
		assert_eq!(registry.mcp_stopped(), vec!["lazy_missing".to_string()]);
		assert!(registry.forget_mcp("lazy_missing").await.is_err());
		registry.rebuild_root_server();
		assert_eq!(
			registry.server.snapshot().names().count(),
			ROOT_NATIVE_TOOL_NAMES.len()
		);
		assert!(registry.shutdown().await.is_empty());
	}

	/// The smallest stdio MCP server: one tool, newline-delimited JSON-RPC, no notifications.
	const ECHO_MCP: &str = r#"import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    if method == "initialize":
        result = {"protocolVersion": msg["params"]["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "echo", "version": "0"}}
    elif method == "tools/list":
        result = {"tools": [{"name": "echo", "description": "Echoes its text", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}}]}
    elif method is None or "id" not in msg:
        continue
    else:
        result = {}
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}) + "\n")
    sys.stdout.flush()
"#;

	#[tokio::test]
	#[cfg(unix)]
	async fn a_server_can_be_switched_off_once_it_is_on() {
		let dir =
			std::env::temp_dir().join(format!("refinery-mcp-off-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		std::fs::write(dir.join("echo_mcp.py"), ECHO_MCP).unwrap();
		let command: &'static str = Box::leak(
			format!("python3 {}", dir.join("echo_mcp.py").display()).into_boxed_str(),
		);
		let specs = vec![McpServerSpec::new_static("echo", command)];
		let mut registry = ToolRegistry::new_lazy(&specs);
		assert_eq!(registry.mcp_stopped(), vec!["echo".to_string()]);

		let summary = registry.discover_mcp("echo").await.unwrap();
		assert_eq!(
			(summary.connected, summary.tools),
			(1, 1),
			"{:?}",
			registry.warnings
		);
		assert!(registry.mcp_stopped().is_empty());
		registry.rebuild_root_server();
		assert!(
			registry
				.server
				.snapshot()
				.names()
				.any(|name| name.contains("echo"))
		);

		let off = registry.forget_mcp("echo").await.unwrap();
		assert_eq!(off.stopped, vec!["echo".to_string()]);
		assert!(off.stalled.is_empty(), "{:?}", off.stalled);
		assert!(registry.mcp_tools_by_server.is_empty() && registry.clients.is_empty());
		assert_eq!(registry.mcp_stopped(), vec!["echo".to_string()]);
		assert!(registry.forget_mcp("echo").await.is_err());
		registry.shutdown().await;

		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn servers_on_and_off_are_listed_apart() {
		let mut registry = ToolRegistry::new_lazy(DEFAULT_MCP_SERVERS);
		let off = registry.mcp_stopped();
		assert_eq!(off.len(), DEFAULT_MCP_SERVERS.len());
		assert!(off.contains(&"ddgs".to_string()) && off.contains(&"cdp".to_string()));
		// Connected servers leave the off list, whichever way their names are spelled.
		registry.mcp_connected.push(("CDP".into(), 0));
		assert!(!registry.mcp_stopped().contains(&"cdp".to_string()));
		registry.mcp_connected.clear();
		registry.mcp_specs[0].disabled = true;
		assert!(!registry.mcp_stopped().contains(&"ddgs".to_string()));
	}
}
