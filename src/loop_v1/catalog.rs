//! Which tools exist, and which a session, a model or a role is offered: the one list of the
//! native tools and what it derives, the model ceilings, the root sets, and the running
//! registry that mounts them.
//!
//! Submodules:
//! - [`profiles`]: intersection-only native tool ceilings for model presets.
//! - [`root_set`]: the Standard and Mayor ceilings and the root allowlists.
//! - [`tool_pack`]: the deterministic compiler of a role and a depth into tool names.
//! - [`tool_registry`]: [`ToolRegistry`], its MCP connections, and the workspace status
//!   helpers the UI reads.

use std::{collections::BTreeMap, sync::LazyLock};

use rig::tool::{
	DynamicTool,
	server::{ToolServer, ToolServerHandle},
};

use crate::loop_v1::agent::prune::json_serialized_len;

/// Every native tool's type, written once, in root mounting order, each with where it is
/// mounted. Everything that used to repeat them by hand expands this list:
/// [`ROOT_NATIVE_TOOL_NAMES`], the schema byte table, the root server's mount chain, and the
/// per-name mount in [`tool_pack`](super::tool_pack). `root` marks a tool in the root lists
/// that a child sandbox's pack can also name; `root_only` marks the four that had no
/// `mount_tool` arm at base — [`commit_host_patch`](crate::loop_v1::swarm::host_patch) because
/// its doc says an explicit user request lands the host workspace itself, never a scoped
/// subagent's worktree, [`image_gen`](crate::loop_v1::image::r#gen) because it is offered only
/// when something can
/// draw with it and the pack compiler reads only the request, and `recall` and `remember`
/// for no written reason: it is how the base had them; `child_only` marks a tool a child
/// sandbox mounts that the root never offers — no tool is pack-only today, so it holds no
/// entry and is kept for the first one. A `macro_rules!` is in scope only from its
/// definition on, in the crate's module order, so the list lives here, in `catalog.rs`,
/// before the `mod` declarations of [`profiles`], [`root_set`], [`tool_pack`] and
/// [`tool_registry`], the other modules that expand it.
macro_rules! native_tools {
	($mac:ident, $recv:tt, $cmp:tt) => {
		$mac!(
			$recv,
			$cmp,
			[ ]
				root(crate::loop_v1::tools::fs_read::ReadDirectory),
				root(crate::loop_v1::tools::fs_read::ReadFile),
				root(crate::loop_v1::tools::outline::FileOutline),
				root(crate::loop_v1::tools::code_context::CodeContext),
				root(crate::loop_v1::tools::grep::Grep),
				root(crate::loop_v1::tools::inspect_crate::InspectCrate),
				root(crate::loop_v1::tools::fs_write::CreateDirectory),
				root(crate::loop_v1::tools::fs_write::WriteFile),
				root(crate::loop_v1::tools::fs_write::AppendFile),
				root(crate::loop_v1::tools::fs_write::PatchLines),
				root(crate::loop_v1::tools::fs_write::MoveFile),
				root(crate::loop_v1::tools::fs_write::DeleteFile),
				root(crate::loop_v1::tools::refactor::RefactorRename),
				root(crate::loop_v1::tools::ast_query::AstQuery),
				root(crate::loop_v1::tools::checkpoint::CheckpointWorkspace),
				root(crate::loop_v1::tools::find_symbol::FindSymbol),
				root(crate::loop_v1::swarm::delegate::DelegateTask),
				root(crate::loop_v1::swarm::orchestrate::SwarmOrchestrate),
				root(crate::loop_v1::swarm::EscalateBlocker),
				root(crate::loop_v1::tools::cargo::CargoCheck),
				root(crate::loop_v1::tools::cargo::CargoFmt),
				root(crate::loop_v1::tools::cargo::CargoTest),
				root(crate::loop_v1::tools::cargo::CargoVerify),
				root(crate::loop_v1::tools::diff::WorkspaceDiff),
				root_only(crate::loop_v1::swarm::host_patch::CommitHostPatch),
				root(crate::loop_v1::tools::web::WebFetch),
				root(crate::loop_v1::tools::web::DocsSearch),
				root(crate::loop_v1::tools::data::CsvProfile),
				root(crate::loop_v1::tools::osint::DnsLookup),
				root(crate::loop_v1::tools::osint::TlsCert),
				root(crate::loop_v1::tools::osint::HttpHeaders),
				root(crate::loop_v1::tools::osint_lookup::RdapLookup),
				root(crate::loop_v1::tools::osint_lookup::CertHistory),
				root(crate::loop_v1::tools::osint_lookup::HostProfile),
				root(crate::loop_v1::tools::ioc::IocExtract),
				root(crate::loop_v1::tools::ioc::IocCheck),
				root(crate::loop_v1::tools::mail::EmailHeaders),
				root(crate::loop_v1::tools::sanctions::SanctionsCheck),
				root(crate::loop_v1::tools::public_record::ContractLookup),
				root(crate::loop_v1::tools::public_record::CongressSearch),
				root(crate::loop_v1::tools::public_record::GovinfoSearch),
				root(crate::loop_v1::tools::public_record::CrsSearch),
				root(crate::loop_v1::tools::attack::AttackLookup),
				root(crate::loop_v1::tools::advisory::AdvisoryLookup),
				root(crate::loop_v1::tools::public_record::CaseLookup),
				root(crate::loop_v1::tools::country::CountryProfile),
				root(crate::loop_v1::tools::datasheet::DatasheetLookup),
				root(crate::loop_v1::tools::public_record::EdgarFiling),
				root(crate::loop_v1::tools::spc::SpcChart),
				root(crate::loop_v1::tools::feeds::FlightTrack),
				root(crate::loop_v1::tools::feeds::ShipTrack),
				root(crate::loop_v1::tools::sam::SamLookup),
				root(crate::loop_v1::skills::SkillTool),
				root_only(crate::loop_v1::memory::Recall),
				root_only(crate::loop_v1::memory::Remember),
				root(crate::loop_v1::memory::SourceSearch),
				root(crate::loop_v1::memory::SourceOpen),
				root(crate::loop_v1::tools::ach::Ach),
				root(crate::loop_v1::decide::tool::Decide),
				root(crate::loop_v1::memory::DossierAdd),
				root(crate::loop_v1::memory::DossierLink),
				root(crate::loop_v1::memory::DossierQuery),
				root(crate::loop_v1::tools::search::WebSearch),
				root(crate::loop_v1::tools::wayback::WaybackFetch),
				root(crate::loop_v1::tools::wayback::WaybackLookup),
				root(crate::loop_v1::tools::rss::FeedRead),
				root(crate::loop_v1::tools::watch::WatchTool),
				root(crate::loop_v1::tools::library::LibrarySearch),
				root(crate::loop_v1::tools::library::LibraryAdd),
				root(crate::loop_v1::tools::library::XlsxRead),
				root(crate::loop_v1::tools::pdf::PdfRead),
				root(crate::loop_v1::image::read::ImageRead),
				root(crate::loop_v1::tools::pdf::PdfWrite),
				root(crate::loop_v1::tools::host_audit::HostAudit),
				root(crate::loop_v1::tools::shell::Shell),
				root_only(crate::loop_v1::image::r#gen::ImageGen),
		)
	};
}

/// The `NAME` of every root tool (`root` and `root_only` alike), in list order; any
/// `child_only` one is skipped (none today).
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

/// Canonical native tools mounted in the root ToolRegistry in mounting order.
/// Mounting is not exposure: `root_allowed_tool_names_for_model` applies the active profile.
pub(crate) const ROOT_NATIVE_TOOL_NAMES: &[&str] = native_tools!(root_names, _, _);

/// Number of built-in tools mounted in [`ToolRegistry`]. Active model/role schemas are narrower.
pub(crate) const NATIVE_TOOL_COUNT: usize = ROOT_NATIVE_TOOL_NAMES.len();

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

pub(super) static NATIVE_TOOL_SCHEMA_BYTES: LazyLock<BTreeMap<&'static str, usize>> =
	LazyLock::new(|| {
		let mut map = BTreeMap::new();
		native_tools!(schema_bytes, map, _);
		map
	});

/// Look up precomputed wire schema bytes for a native tool.
pub(crate) fn native_tool_schema_bytes(name: &str) -> Option<usize> {
	NATIVE_TOOL_SCHEMA_BYTES.get(name).copied()
}

/// The `NAME` of every native tool the per-name mount in `tool_pack` has an arm for: the
/// pack-mountable roots and any child-only ones (none today). The `root_only` four get no
/// arm and reach the mount's `unreachable!`, exactly as they did before the list existed.
/// For the tests.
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

/// Mount the native tools on the root server: the dynamic MCP tools first, then every root
/// tool (`root` and `root_only` alike) in mounting order. Any `child_only` one is skipped
/// (none today).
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
// in scope only from its definition on, in the module's textual order, and `tool_pack` and
// the tests expand these.
pub(crate) mod profiles;
pub(crate) mod root_set;
#[cfg(test)]
mod tests;
pub(crate) mod tool_pack;
pub(crate) mod tool_registry;

#[cfg(test)]
pub(crate) use root_set::{
	GIT_REQUIRED_TOOL_NAMES, MAYOR_NATIVE_TOOL_NAMES, root_allowed_tool_names,
};
pub(crate) use root_set::{
	ToolSchemaCostEstimate, estimate_active_tools_schema_cost, native_count,
	root_allowed_tool_names_for_model, root_tools,
};
pub(crate) use tool_pack::{ToolPackRequest, compile};
pub(crate) use tool_registry::{
	ToolRegistry, workspace_display_name, workspace_pending_verification,
	workspace_unverified_count,
};
#[cfg(test)]
pub(crate) use tool_registry::{build_subagent_tool_server, build_subagent_tool_server_at};

pub(crate) fn root_tool_server(tools: Vec<DynamicTool>) -> ToolServerHandle {
	let server = ToolServer::new().dynamic_tools(tools);
	native_tools!(mount_root, server, _)
}
