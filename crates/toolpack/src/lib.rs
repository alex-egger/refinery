#![forbid(unsafe_code)]

//! Which tools exist by name, and which a model, a mode or a role is offered: the one list of
//! the native tools' names, the packs and ceilings written from it, and the seam through which
//! a server is given a tool it names.
//!
//! Nothing here knows how a tool is built. The packs, the ceilings and the allowlists are names,
//! so the budget hook, the skills and the swarm may ask what a role or a model is offered
//! without standing on the registry that mounts the tools. The registry keeps the typed twin of
//! the list below, and one of its tests holds the two to the same names in the same order.
//!
//! Submodules:
//! - [`profiles`]: intersection-only native tool ceilings for model presets.
//! - [`root_set`]: the Standard and Mayor ceilings and the root allowlists.
//! - [`switches`]: what one lab run leaves out or keeps only, subtracted from every list.
//! - [`tool_pack`]: the deterministic compiler of a role and a depth into tool names.
//! - [`mounting`]: giving a server the native tool a name stands for.

/// Every native tool's name, written once, in root mounting order, each with where it is
/// mounted. Everything that used to repeat them by hand expands this list:
/// [`ROOT_NATIVE_TOOL_NAMES`] and the packs' and ceilings' knowledge of what is a native tool.
/// `root` marks a tool in the root lists that a child sandbox's pack can also name; `root_only`
/// marks the three that a pack never names: `commit_host_patch`, because an explicit user
/// request lands the host workspace itself, never a scoped subagent's worktree; `image_gen`,
/// because it is offered only when something can draw with it and the pack compiler reads only
/// the request; and `remember`, because a note is written into later prompts of the workspace
/// it was saved in, so who may write one stays with the interactive session - its read half
/// `recall` is every hosted agent's. `child_only` marks a tool a child sandbox mounts that the
/// root never offers: no tool is pack-only today, so it holds no entry and is kept for the
/// first one.
///
/// A `macro_rules!` is in scope only from its definition on, in the crate's module order, so
/// the list and the group table below live here, before the `mod` declarations of
/// [`profiles`], [`root_set`] and [`tool_pack`], the modules that expand them.
macro_rules! native_tools {
	($mac:ident, $recv:tt, $cmp:tt) => {
		$mac!(
			$recv,
			$cmp,
			[ ]
			root("read_directory"),
			root("read_file"),
			root("file_outline"),
			root("code_context"),
			root("grep"),
			root("inspect_crate"),
			root("create_directory"),
			root("write_file"),
			root("append_file"),
			root("patch_lines"),
			root("move_file"),
			root("delete_file"),
			root("refactor_rename"),
			root("ast_query"),
			root("checkpoint_workspace"),
			root("find_symbol"),
			root("delegate_task"),
			root("swarm_orchestrate"),
			root("escalate_blocker"),
			root("cargo_check"),
			root("cargo_fmt"),
			root("cargo_test"),
			root("cargo_verify"),
			root("workspace_diff"),
			root_only("commit_host_patch"),
			root("web_fetch"),
			root("docs_search"),
			root("csv_profile"),
			root("dns_lookup"),
			root("tls_cert"),
			root("http_headers"),
			root("rdap_lookup"),
			root("cert_history"),
			root("host_profile"),
			root("ioc_extract"),
			root("ioc_check"),
			root("email_headers"),
			root("sanctions_check"),
			root("contract_lookup"),
			root("congress_search"),
			root("govinfo_search"),
			root("crs_search"),
			root("attack_lookup"),
			root("advisory_lookup"),
			root("case_lookup"),
			root("country_profile"),
			root("datasheet_lookup"),
			root("edgar_filing"),
			root("spc_chart"),
			root("flight_track"),
			root("ship_track"),
			root("sam_lookup"),
			root("skill"),
			root("recall"),
			root_only("remember"),
			root("scratchpad"),
			root("ooda"),
			root("post"),
			root("board"),
			root("ask_worker"),
			root("source_search"),
			root("source_open"),
			root("ach"),
			root("decide"),
			root("dossier_add"),
			root("dossier_link"),
			root("dossier_query"),
			root("web_search"),
			root("wayback_fetch"),
			root("wayback_lookup"),
			root("feed_read"),
			root("watch"),
			root("library_search"),
			root("library_add"),
			root("xlsx_read"),
			root("pdf_read"),
			root("image_read"),
			root("pdf_write"),
			root("host_audit"),
			root("shell"),
			root_only("image_gen"),
		)
	};
}

/// The name of every root tool (`root` and `root_only` alike), in list order; any
/// `child_only` one is skipped (none today).
macro_rules! root_names {
	($recv:tt, $cmp:tt, [ $($names:tt)* ] child_only($name:literal) , $($rest:tt)*) => {
		root_names!($recv, $cmp, [ $($names)* ] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($names:tt)* ] $scope:ident($name:literal) , $($rest:tt)*) => {
		root_names!($recv, $cmp, [ $($names)* $name, ] $($rest)*)
	};
	($recv:tt, $cmp:tt, [ $($names:tt)* ]) => {
		&[$($names)*]
	};
}

/// Every native tool the root server mounts, by name, in mounting order. Mounting is not
/// exposure: [`root_set::root_tools`] applies the active mode and ceiling.
pub const ROOT_NATIVE_TOOL_NAMES: &[&str] = native_tools!(root_names, _, _);

/// How many native tools there are. What a model or a role is offered is narrower.
pub const NATIVE_TOOL_COUNT: usize = ROOT_NATIVE_TOOL_NAMES.len();

/// How many tools a pack's parts hold in all.
const fn pack_len(parts: &[&[&str]]) -> usize {
	let mut n = 0;
	let mut i = 0;
	while i < parts.len() {
		n += parts[i].len();
		i += 1;
	}
	n
}

/// A pack's parts, in the order written, as one flat array.
const fn pack_flatten<'a, const N: usize>(parts: &[&'a [&'a str]]) -> [&'a str; N] {
	let mut out: [&str; N] = [""; N];
	let mut i = 0;
	let mut k = 0;
	while i < parts.len() {
		let part = parts[i];
		let mut j = 0;
		while j < part.len() {
			out[k] = part[j];
			k += 1;
			j += 1;
		}
		i += 1;
	}
	out
}

/// The tool groups every pack and ceiling in this module is written from.
///
/// A list is a sequence of group names and single tool names, in the order the tools are
/// mounted; `pack!` flattens them at compile time, so a list's order is exactly what is
/// written and a tool added to a group reaches every list that names it. A group name that
/// is not in the table below is a compile error, not a silent tool.
///
/// | group | tools |
/// |---|---|
/// | `FILESYSTEM` | `read_directory`, `read_file` |
/// | `CODE_READ` | `file_outline`, `code_context`, `grep` |
/// | `TABLES` | `csv_profile`, `xlsx_read` |
/// | `WEB` | `web_fetch`, `docs_search` |
/// | `SOURCES` | `source_search`, `source_open` |
/// | `WEB_SOURCES` | `WEB`, then `SOURCES` |
/// | `FEDERAL` | `congress_search`, `govinfo_search`, `crs_search` |
/// | `FEDERAL_AWARDS` | `contract_lookup`, then `FEDERAL` |
/// | `SHELL_ESCALATE` | `shell`, `escalate_blocker` |
/// | `RUN_MEMORY` | `scratchpad`, `ooda` |
/// | `NOTES` | `recall` |
/// | `BOARD` | `post`, `board` |
macro_rules! pack {
	($($part:tt),* $(,)?) => {{
		const PARTS: &[&[&str]] = &[ $( pack!(@ $part) ),* ];
		const N: usize = crate::pack_len(PARTS);
		const BUF: [&str; N] = crate::pack_flatten::<N>(PARTS);
		&BUF
	}};
	(@ FILESYSTEM) => {
		&["read_directory", "read_file"]
	};
	(@ CODE_READ) => {
		&["file_outline", "code_context", "grep"]
	};
	(@ TABLES) => {
		&["csv_profile", "xlsx_read"]
	};
	(@ WEB) => {
		&["web_fetch", "docs_search"]
	};
	(@ SOURCES) => {
		&["source_search", "source_open"]
	};
	(@ WEB_SOURCES) => {
		&["web_fetch", "docs_search", "source_search", "source_open"]
	};
	(@ FEDERAL) => {
		&["congress_search", "govinfo_search", "crs_search"]
	};
	(@ FEDERAL_AWARDS) => {
		&["contract_lookup", "congress_search", "govinfo_search", "crs_search"]
	};
	(@ SHELL_ESCALATE) => {
		&["shell", "escalate_blocker"]
	};
	(@ RUN_MEMORY) => {
		&["scratchpad", "ooda"]
	};
	(@ NOTES) => {
		&["recall"]
	};
	(@ BOARD) => {
		&["post", "board"]
	};
	(@ $tool:literal) => {
		&[$tool]
	};
}
pub mod mounting;
pub mod profiles;
pub mod root_set;
pub mod switches;
pub mod tool_pack;

pub use root_set::{
	GIT_REQUIRED_TOOL_NAMES, MAYOR_NATIVE_TOOL_NAMES, mayor_allowed_tool_names, native_count,
	root_allowed_tool_names_for_model, root_tools,
};
pub use switches::ToolSwitches;
pub use tool_pack::{CompiledToolPack, ToolPackRequest, compile};

/// The tests of the offer lists and of the switches run in one process with the state they read:
/// the switches a test installs, and a session one of them degrades, change every list built
/// meanwhile. Each of those tests holds this lock for its whole body, so no list is ever built
/// under another test's.
#[cfg(test)]
pub(crate) static LIST_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());
