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
/// `root` marks a tool in the root lists that a child sandbox's pack can also name, and
/// `root_only` one that a pack never names —
/// [`image_gen`](refinery_image) because it is offered only when something can draw with it
/// and the pack compiler reads only the request, and `remember` because a note is written
/// into later prompts of the workspace it was saved in, so who may write one stays with the
/// interactive session, its read half `recall` being every hosted agent's. The same two,
/// `above` and `above_only`, mark the six
/// built in the crates above the toolpack, which cannot name their types; the one of them a
/// pack never names is [`commit_host_patch`](refinery_swarm), because its doc says an
/// explicit user request lands the host workspace itself, never a scoped subagent's worktree.
/// `child_only` marks a tool a child sandbox mounts that the root never offers — no tool is
/// pack-only today, so it holds no entry and is kept for the first one.
///
/// A tool built below is mounted by the toolpack from its own list, so that the compiler
/// builds the tool's server side once. The root's mount chain goes to that mounting by name,
/// and so does the per-name mount for everything but the six above, which are mounted here by
/// type. A `macro_rules!` is in scope only from its definition on, in the crate's module
/// order, so the list lives here, in the crate root, before the `mod` declarations of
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
				above(refinery_swarm::delegate::DelegateTask),
				above(refinery_swarm::orchestrate::SwarmOrchestrate),
				above(refinery_swarm::EscalateBlocker),
				root(refinery_tools::cargo::CargoCheck),
				root(refinery_tools::cargo::CargoFmt),
				root(refinery_tools::cargo::CargoTest),
				root(refinery_tools::cargo::CargoVerify),
				root(refinery_tools::diff::WorkspaceDiff),
				above_only(refinery_swarm::host_patch::CommitHostPatch),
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
				above(refinery_skills::SkillTool),
				root(refinery_memory::Recall),
				root_only(refinery_memory::Remember),
				root(refinery_tools::scratchpad::Scratchpad),
				root(refinery_tools::ooda::Ooda),
				above(refinery_swarm::board::Post),
				above(refinery_swarm::board::BoardTool),
				above(refinery_swarm::board::AskWorker),
				root(refinery_memory::SourceSearch),
				root(refinery_memory::SourceOpen),
				root(refinery_tools::ach::Ach),
				above(refinery_decide::tool::Decide),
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

/// The `NAME` of every native tool a pack can name: the mountable roots, and any child-only
/// ones (none today). The three mounted at the root alone are left out. For the tests.
#[cfg(test)]
macro_rules! pack_names {
	($recv:tt, $cmp:tt, [ $($names:tt)* ] root_only($t:path) , $($rest:tt)*) => {
		pack_names!($recv, $cmp, [ $($names)* ] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($names:tt)* ] above_only($t:path) , $($rest:tt)*) => {
		pack_names!($recv, $cmp, [ $($names)* ] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($names:tt)* ] $scope:ident($t:path) , $($rest:tt)*) => {
		pack_names!($recv, $cmp, [ $($names)* <$t as rig::tool::Tool>::NAME, ] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($names:tt)* ]) => {
		&[$($names)*]
	};
}

/// The `NAME` of every tool on the list in its order, the `root_only` four and the six from
/// above included.
macro_rules! root_names {
	($recv:tt, $cmp:tt, [ $($names:tt)* ] child_only($t:path) , $($rest:tt)*) => {
		root_names!($recv, $cmp, [ $($names)* ] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($names:tt)* ] $scope:ident($t:path) , $($rest:tt)*) => {
		root_names!($recv, $cmp, [ $($names)* <$t as rig::tool::Tool>::NAME, ] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($names:tt)* ]) => {
		&[$($names)*]
	};
}

/// The native tools the root server mounts, in mounting order.
const ROOT_MOUNT_ORDER: &[&str] = native_tools!(root_names, _, _);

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

/// ToolServer accepts typed tools, not names: map each compiled static name back to the
/// native tool it stands for, without unsafe casts or borrowed registrations. The six built
/// above the toolpack are mounted here, by their types, which nothing below can name. Every
/// other tool is the toolpack's to mount, from its own list, so that a tool's server side is
/// compiled in one crate.
pub(crate) fn mount_tool(server: ToolServer, name: &str) -> ToolServer {
	macro_rules! above_mount {
		($recv:tt, $cmp:tt, [ $($ifs:tt)* ] root($t:path) , $($rest:tt)*) => {
			above_mount!($recv, $cmp, [ $($ifs)* ] $($rest)*)
		};
		($recv:tt, $cmp:tt, [ $($ifs:tt)* ] root_only($t:path) , $($rest:tt)*) => {
			above_mount!($recv, $cmp, [ $($ifs)* ] $($rest)*)
		};
		($recv:tt, $cmp:tt, [ $($ifs:tt)* ] child_only($t:path) , $($rest:tt)*) => {
			above_mount!($recv, $cmp, [ $($ifs)* ] $($rest)*)
		};
		($recv:tt, $cmp:tt, [ $($ifs:tt)* ] $scope:ident($t:path) , $($rest:tt)*) => {
			above_mount!($recv, $cmp, [ $($ifs)* if $cmp == <$t as rig::tool::Tool>::NAME { $recv.tool($t) } else ] $($rest)*)
		};
		($recv:tt, $cmp:tt, [ $($ifs:tt)* ]) => {
			$($ifs)* { refinery_toolpack::mounting::builtin::mount_tool($recv, $cmp) }
		};
	}
	native_tools!(above_mount, server, name)
}

/// The registry's own way with a name: the native tool it stands for. Given to the toolpack's
/// mounting as the registry is built, so that a server assembled from names, a subagent's
/// chiefly, is mounted by the one place that knows every tool.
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
/// tool by its name, in mounting order, as a pack's server mounts them.
pub(crate) fn root_tool_server(tools: Vec<DynamicTool>) -> ToolServerHandle {
	arm_mounting();
	ROOT_MOUNT_ORDER
		.iter()
		.copied()
		.fold(ToolServer::new().dynamic_tools(tools), mount_tool)
		.run()
}
