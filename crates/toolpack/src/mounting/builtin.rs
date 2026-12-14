//! The native tools of the crates below this one, by type, and the mounting of them by name.
//!
//! The list is the part of the toolpack's name list that is built below:
//! [`crate::ROOT_NATIVE_TOOL_NAMES`]
//! without [`ABOVE_TOOL_NAMES`], the six the registry above adds, in the same order. A test
//! holds it to that. With this, a server assembled from a pack of ordinary tools is mounted
//! wherever it is built, registry or none; only a pack naming one of the six needs the
//! registry's mounting ([`crate::mounting`]).

use rig::tool::server::ToolServer;

/// The tools the registry above adds, which nothing below can know the type of: the swarm's
/// own four and its three board tools, the `skill` tool and `decide`.
pub const ABOVE_TOOL_NAMES: &[&str] = &[
	"delegate_task",
	"swarm_orchestrate",
	"escalate_blocker",
	"commit_host_patch",
	"skill",
	"decide",
	"post",
	"board",
	"ask_worker",
];

/// Every native tool built in a crate below this one, by type, in the name list's order, each
/// with where it is mounted, as in the registry's own list. `root_only` marks a tool no pack
/// names: the root server mounts it through [`mount_tool`] like any other, and nothing else
/// asks for it.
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
			root(refinery_tools::cargo::CargoCheck),
			root(refinery_tools::cargo::CargoFmt),
			root(refinery_tools::cargo::CargoTest),
			root(refinery_tools::cargo::CargoVerify),
			root(refinery_tools::diff::WorkspaceDiff),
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
			root(refinery_memory::Recall),
			root_only(refinery_memory::Remember),
			root(refinery_tools::scratchpad::Scratchpad),
			root(refinery_tools::ooda::Ooda),
			root(refinery_memory::SourceSearch),
			root(refinery_memory::SourceOpen),
			root(refinery_tools::ach::Ach),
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

/// The `NAME` of every tool on the list. For the tests.
#[cfg(test)]
macro_rules! typed_names {
	($recv:tt, $cmp:tt, [ $($names:tt)* ] $scope:ident($t:path) , $($rest:tt)*) => {
		typed_names!($recv, $cmp, [ $($names)* <$t as rig::tool::Tool>::NAME, ] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($names:tt)* ]) => {
		&[$($names)*]
	};
}

/// `server` with the native tool called `name` mounted on it, when a crate below builds it.
/// The registry mounts every such tool here, the root server's chain and a pack's server
/// alike, so that each one is built in this crate alone. A name no tool here has is a fault of
/// the list the name came from, and the mount says so itself.
pub fn mount_tool(server: ToolServer, name: &str) -> ToolServer {
	macro_rules! by_name {
		($recv:tt, $cmp:tt, [ $($ifs:tt)* ] $scope:ident($t:path) , $($rest:tt)*) => {
			by_name!($recv, $cmp, [ $($ifs)* if $cmp == <$t as rig::tool::Tool>::NAME { $recv.tool($t) } else ] $($rest)*)
		};
		($recv:tt, $cmp:tt, [ $($ifs:tt)* ]) => {
			$($ifs)* { unreachable!("unmapped native tool name: {}", $cmp) }
		};
	}
	native_tools!(by_name, server, name)
}

#[cfg(test)]
mod tests;
