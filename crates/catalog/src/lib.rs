#![forbid(unsafe_code)]

//! The native tools as the running registry knows them: the one list of their types and what
//! it derives, and the registry that mounts them. Which tools a model, a mode or a role is
//! offered is names alone, and lives one crate down, in `refinery_toolpack`.
//!
//! Submodules:
//! - `tool_registry`: [`ToolRegistry`], its MCP connections, and the workspace status
//!   helpers the UI reads.

use std::{
	collections::{BTreeMap, BTreeSet},
	sync::{Arc, LazyLock},
};

use rig::tool::{
	DynamicTool,
	server::{ToolServer, ToolServerHandle},
};

use refinery_base::json_serialized_len;
use refinery_mcp::catalog_mcp_schema_metrics;
use refinery_toolpack::mounting::ToolMounting;

/// Every native tool's type, written once, in root mounting order, each with where it is
/// mounted. Everything that used to repeat them by hand expands this list: the schema byte
/// table, the root server's mount chain, and the per-name mount. The list of the same tools
/// by name, which the packs and the ceilings are written from, is `refinery_toolpack`'s, and
/// a test here holds the two to the same names in the same order.
///
/// `root` marks a tool in the root lists that a child sandbox's pack can also name;
/// `root_only` marks the four that a pack never names —
/// [`commit_host_patch`](refinery_swarm) because its doc says an explicit user
/// request lands the host workspace itself, never a scoped subagent's worktree,
/// [`image_gen`](refinery_image) because it is offered only when something can draw with it
/// and the pack compiler reads only the request, and `recall` and `remember` for no written
/// reason: it is how the base had them; `child_only` marks a tool a child sandbox mounts that
/// the root never offers — no tool is pack-only today, so it holds no entry and is kept for
/// the first one. A `macro_rules!` is in scope only from its definition on, in the crate's
/// module order, so the list lives here, in `catalog.rs`, before the `mod` declarations of
/// [`tool_registry`] and the tests, the modules that expand it.
macro_rules! native_tools {
	($mac:ident, $recv:tt, $cmp:tt) => {
		$mac!(
			$recv,
			$cmp,
			[ ]
				root(refinery_tools::fs_read::ReadDirectory),
				root(refinery_tools::fs_read::ReadFile),
				root(refinery_tools::outline::FileOutline),
				root(refinery_tools::code_context::CodeContext),
				root(refinery_tools::grep::Grep),
				root(refinery_tools::inspect_crate::InspectCrate),
				root(refinery_tools::fs_write::CreateDirectory),
				root(refinery_tools::fs_write::WriteFile),
				root(refinery_tools::fs_write::AppendFile),
				root(refinery_tools::fs_write::PatchLines),
				root(refinery_tools::fs_write::MoveFile),
				root(refinery_tools::fs_write::DeleteFile),
				root(refinery_tools::refactor::RefactorRename),
				root(refinery_tools::ast_query::AstQuery),
				root(refinery_tools::checkpoint::CheckpointWorkspace),
				root(refinery_tools::find_symbol::FindSymbol),
				root(refinery_swarm::delegate::DelegateTask),
				root(refinery_swarm::orchestrate::SwarmOrchestrate),
				root(refinery_swarm::EscalateBlocker),
				root(refinery_tools::cargo::CargoCheck),
				root(refinery_tools::cargo::CargoFmt),
				root(refinery_tools::cargo::CargoTest),
				root(refinery_tools::cargo::CargoVerify),
				root(refinery_tools::diff::WorkspaceDiff),
				root_only(refinery_swarm::host_patch::CommitHostPatch),
				root(refinery_tools::web::WebFetch),
				root(refinery_tools::web::DocsSearch),
				root(refinery_tools::data::CsvProfile),
				root(refinery_tools::osint::DnsLookup),
				root(refinery_tools::osint::TlsCert),
				root(refinery_tools::osint::HttpHeaders),
				root(refinery_tools::osint_lookup::RdapLookup),
				root(refinery_tools::osint_lookup::CertHistory),
				root(refinery_tools::osint_lookup::HostProfile),
				root(refinery_tools::ioc::IocExtract),
				root(refinery_tools::ioc::IocCheck),
				root(refinery_tools::mail::EmailHeaders),
				root(refinery_tools::sanctions::SanctionsCheck),
				root(refinery_tools::public_record::ContractLookup),
				root(refinery_tools::public_record::CongressSearch),
				root(refinery_tools::public_record::GovinfoSearch),
				root(refinery_tools::public_record::CrsSearch),
				root(refinery_tools::attack::AttackLookup),
				root(refinery_tools::advisory::AdvisoryLookup),
				root(refinery_tools::public_record::CaseLookup),
				root(refinery_tools::country::CountryProfile),
				root(refinery_tools::datasheet::DatasheetLookup),
				root(refinery_tools::public_record::EdgarFiling),
				root(refinery_tools::spc::SpcChart),
				root(refinery_tools::feeds::FlightTrack),
				root(refinery_tools::feeds::ShipTrack),
				root(refinery_tools::sam::SamLookup),
				root(refinery_skills::SkillTool),
				root_only(refinery_memory::Recall),
				root_only(refinery_memory::Remember),
				root(refinery_memory::SourceSearch),
				root(refinery_memory::SourceOpen),
				root(refinery_tools::ach::Ach),
				root(refinery_decide::tool::Decide),
				root(refinery_memory::DossierAdd),
				root(refinery_memory::DossierLink),
				root(refinery_memory::DossierQuery),
				root(refinery_tools::search::WebSearch),
				root(refinery_tools::wayback::WaybackFetch),
				root(refinery_tools::wayback::WaybackLookup),
				root(refinery_tools::rss::FeedRead),
				root(refinery_tools::watch::WatchTool),
				root(refinery_tools::library::LibrarySearch),
				root(refinery_tools::library::LibraryAdd),
				root(refinery_tools::library::XlsxRead),
				root(refinery_tools::pdf::PdfRead),
				root(refinery_image::read::ImageRead),
				root(refinery_tools::pdf::PdfWrite),
				root(refinery_tools::host_audit::HostAudit),
				root(refinery_tools::shell::Shell),
				root_only(refinery_image::generate::ImageGen),
		)
	};
}

/// One schema byte entry per native tool on the list; inserted into the map the caller
/// named.
macro_rules! schema_bytes {
	($recv:tt, $cmp:tt, [ $($entries:tt)* ] $scope:ident($t:path) , $($rest:tt)*) => {
		schema_bytes!($recv, $cmp, [
			$($entries)*
			$recv.insert(<$t as rig::tool::Tool>::NAME, json_serialized_len(&rig::tool::tool_definition(&$t)));
		] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($entries:tt)* ]) => {
		$($entries)*
	};
}

pub(crate) static NATIVE_TOOL_SCHEMA_BYTES: LazyLock<BTreeMap<&'static str, usize>> =
	LazyLock::new(|| {
		let mut map = BTreeMap::new();
		native_tools!(schema_bytes, map, _);
		map
	});

/// Look up precomputed wire schema bytes for a native tool.
pub(crate) fn native_tool_schema_bytes(name: &str) -> Option<usize> {
	NATIVE_TOOL_SCHEMA_BYTES.get(name).copied()
}

/// The `NAME` of every native tool the per-name mount has an arm for: the pack-mountable
/// roots and any child-only ones (none today). The `root_only` four get no arm and reach the
/// mount's `unreachable!`, exactly as they did before the list existed. For the tests.
#[cfg(test)]
macro_rules! pack_names {
	($recv:tt, $cmp:tt, [ $($names:tt)* ] root_only($t:path) , $($rest:tt)*) => {
		pack_names!($recv, $cmp, [ $($names)* ] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($names:tt)* ] $scope:ident($t:path) , $($rest:tt)*) => {
		pack_names!($recv, $cmp, [ $($names)* <$t as rig::tool::Tool>::NAME, ] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($names:tt)* ]) => {
		&[$($names)*]
	};
}

/// The `NAME` of every tool on the list, the `root_only` four included. For the test that
/// holds this list to the toolpack's, which is the same tools by name.
#[cfg(test)]
macro_rules! typed_names {
	($recv:tt, $cmp:tt, [ $($names:tt)* ] $scope:ident($t:path) , $($rest:tt)*) => {
		typed_names!($recv, $cmp, [ $($names)* <$t as rig::tool::Tool>::NAME, ] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($names:tt)* ]) => {
		&[$($names)*]
	};
}

/// The mount chain of the root server: the dynamic MCP tools first, then every root tool
/// (`root` and `root_only` alike) in mounting order. Any `child_only` one is skipped (none
/// today).
macro_rules! mount_root {
	($recv:tt, $cmp:tt, [ $($calls:tt)* ] child_only($t:path) , $($rest:tt)*) => {
		mount_root!($recv, $cmp, [ $($calls)* ] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($calls:tt)* ] $scope:ident($t:path) , $($rest:tt)*) => {
		mount_root!($recv, $cmp, [ $($calls)* .tool($t) ] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($calls:tt)* ]) => {
		$recv$($calls)*.run()
	};
}

// The children are declared here, after the last `macro_rules!` above: a `macro_rules!` is
// in scope only from its definition on, in the module's textual order, and the registry and
// the tests expand these.
#[cfg(test)]
mod tests;
pub(crate) mod tool_registry;

#[cfg(test)]
pub(crate) use refinery_toolpack::root_set::root_allowed_tool_names;
// What the tests here read of the toolpack: the lists the registry's own are held to.
#[cfg(test)]
use refinery_toolpack::{
	GIT_REQUIRED_TOOL_NAMES, MAYOR_NATIVE_TOOL_NAMES, NATIVE_TOOL_COUNT,
	ROOT_NATIVE_TOOL_NAMES, root_tools,
};
pub use tool_registry::{
	ToolRegistry, workspace_display_name, workspace_pending_verification,
	workspace_unverified_count,
};
#[cfg(test)]
pub(crate) use tool_registry::{build_subagent_tool_server, build_subagent_tool_server_at};
/// Breakdown of wire schema sizes and estimated tokens for active tools.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolSchemaCostEstimate {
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
pub fn estimate_active_tools_schema_cost(active_tools: &[String]) -> ToolSchemaCostEstimate {
	estimate_cost_over(active_tools, &catalog_mcp_schema_metrics())
}

/// One estimate, of the tools left active: the native ones against the schema byte table and
/// the MCP ones against `mcp_metrics`, each with the bytes of its schema. A tool of the catalog
/// the active list leaves out is counted as withheld and costs nothing.
pub(crate) fn estimate_cost_over(
	active_tools: &[String],
	mcp_metrics: &[(String, usize)],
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

	let mut mcp_active_count = 0;
	let mut mcp_withheld_count = 0;
	let mut mcp_schema_bytes = 0;

	for (tool_name, bytes) in mcp_metrics {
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

/// ToolServer accepts typed tools, not names: map each compiled static name
/// back to its native tool type without unsafe casts or borrowed registrations.
pub(crate) fn mount_tool(server: ToolServer, name: &str) -> ToolServer {
	// The list in `registry` mounts each native tool by comparing its `NAME`, so a tool
	// is added there and nowhere else. The `root_only` four get no arm, exactly as at
	// base: they fall through to the `unreachable!` below.
	macro_rules! pack_mount {
		($recv:tt, $cmp:tt, [ $($ifs:tt)* ] root_only($t:path) , $($rest:tt)*) => {
			pack_mount!($recv, $cmp, [ $($ifs)* ] $($rest)*)
		};
		($recv:tt, $cmp:tt, [ $($ifs:tt)* ] $scope:ident($t:path) , $($rest:tt)*) => {
			pack_mount!($recv, $cmp, [ $($ifs)* if $cmp == <$t as rig::tool::Tool>::NAME { $recv.tool($t) } else ] $($rest)*)
		};
		($recv:tt, $cmp:tt, [ $($ifs:tt)* ]) => {
			$($ifs)* { unreachable!("unmapped native tool name: {}", $cmp) }
		};
	}
	native_tools!(pack_mount, server, name)
}

/// The registry's own way with a name: the native tool it stands for, by its type. Given to
/// the toolpack's mounting as the registry is built, so that a server assembled from names,
/// a subagent's chiefly, is mounted by the one place that knows every tool.
struct Native;

impl ToolMounting for Native {
	fn mount(&self, server: ToolServer, name: &str) -> ToolServer {
		mount_tool(server, name)
	}
}

/// Say where a name is mounted from: the registry's own way with a tool. A registry says it as
/// it is built, and a command that runs subagents without building one (`refinery swarm`
/// chiefly) says it before the first starts.
pub fn arm_mounting() {
	refinery_toolpack::mounting::install(Arc::new(Native));
}

/// Mount the native tools on the root server: the dynamic MCP tools first, then every root
/// tool in mounting order.
pub(crate) fn root_tool_server(tools: Vec<DynamicTool>) -> ToolServerHandle {
	arm_mounting();
	let server = ToolServer::new().dynamic_tools(tools);
	native_tools!(mount_root, server, _)
}
