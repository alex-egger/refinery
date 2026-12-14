//! What each tool does to a workspace: its class (it reads, it changes files, it runs commands
//! or other agents, or it reaches the network), and the words the prompt uses for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PermissionClass {
	Read,
	Write,
	Run,
	Network,
}

pub const CLASSES: [PermissionClass; 4] = [
	PermissionClass::Read,
	PermissionClass::Write,
	PermissionClass::Run,
	PermissionClass::Network,
];

impl PermissionClass {
	pub fn label(self) -> &'static str {
		match self {
			Self::Read => "read",
			Self::Write => "write",
			Self::Run => "run",
			Self::Network => "network",
		}
	}

	/// The class as `/permissions` names it: one of the four, or all of them.
	pub fn group(word: &str) -> Option<Group> {
		match word.trim().to_ascii_lowercase().as_str() {
			"read" | "reads" => Some(Group::Class(Self::Read)),
			"write" | "writes" | "edit" | "edits" => Some(Group::Class(Self::Write)),
			"run" | "runs" => Some(Group::Class(Self::Run)),
			"network" => Some(Group::Class(Self::Network)),
			"all" | "*" => Some(Group::All),
			_ => None,
		}
	}
}

/// What a `/permissions` answer is about: one class, a tool by name, or everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Group {
	Class(PermissionClass),
	Tool(String),
	All,
}

/// The one tool with a prompt of its own. It is arbitrary, so it asks every time.
pub const SHELL: &str = "shell";

/// What a call does, in the order the prompt names it.
const CLASS_TABLE: &[(&str, PermissionClass)] = &[
	("read_directory", PermissionClass::Read),
	("read_file", PermissionClass::Read),
	("file_outline", PermissionClass::Read),
	("code_context", PermissionClass::Read),
	("grep", PermissionClass::Read),
	("inspect_crate", PermissionClass::Read),
	("find_symbol", PermissionClass::Read),
	("ast_query", PermissionClass::Read),
	("workspace_diff", PermissionClass::Read),
	("pdf_read", PermissionClass::Read),
	("csv_profile", PermissionClass::Read),
	("spc_chart", PermissionClass::Read),
	("image_read", PermissionClass::Read),
	("host_audit", PermissionClass::Read),
	("skill", PermissionClass::Read),
	("recall", PermissionClass::Read),
	("remember", PermissionClass::Write),
	// The pad is the caller's own run memory: it reaches nothing outside the run, so it never asks.
	("scratchpad", PermissionClass::Read),
	// The loop log is run state like the pad, and its read belongs to the steering tools.
	("ooda", PermissionClass::Read),
	// A board note is text between agents: it grants, changes and lands nothing, so it never asks.
	("post", PermissionClass::Read),
	("board", PermissionClass::Read),
	// A question is steered at another agent, like the delegation and the swarm tools it sits
	// beside in the lead pack.
	("ask_worker", PermissionClass::Run),
	("ach", PermissionClass::Write),
	("decide", PermissionClass::Write),
	("dossier_add", PermissionClass::Write),
	("dossier_link", PermissionClass::Write),
	("dossier_query", PermissionClass::Read),
	("library_add", PermissionClass::Write),
	("source_search", PermissionClass::Read),
	("source_open", PermissionClass::Read),
	("library_search", PermissionClass::Read),
	("xlsx_read", PermissionClass::Read),
	("create_directory", PermissionClass::Write),
	("write_file", PermissionClass::Write),
	("append_file", PermissionClass::Write),
	("patch_lines", PermissionClass::Write),
	("move_file", PermissionClass::Write),
	("delete_file", PermissionClass::Write),
	("refactor_rename", PermissionClass::Write),
	("checkpoint_workspace", PermissionClass::Write),
	("pdf_write", PermissionClass::Write),
	("image_gen", PermissionClass::Write),
	("cargo_fmt", PermissionClass::Write),
	("commit_host_patch", PermissionClass::Write),
	("shell", PermissionClass::Run),
	("cargo_check", PermissionClass::Run),
	("cargo_test", PermissionClass::Run),
	("cargo_verify", PermissionClass::Run),
	("delegate_task", PermissionClass::Run),
	("swarm_orchestrate", PermissionClass::Run),
	("escalate_blocker", PermissionClass::Run),
	("web_fetch", PermissionClass::Network),
	("docs_search", PermissionClass::Network),
	("dns_lookup", PermissionClass::Network),
	("tls_cert", PermissionClass::Network),
	("http_headers", PermissionClass::Network),
	("web_search", PermissionClass::Network),
	("wayback_fetch", PermissionClass::Network),
	("wayback_lookup", PermissionClass::Network),
	("feed_read", PermissionClass::Network),
	("watch", PermissionClass::Network),
	("rdap_lookup", PermissionClass::Network),
	("cert_history", PermissionClass::Network),
	("host_profile", PermissionClass::Network),
	("ioc_check", PermissionClass::Network),
	("sanctions_check", PermissionClass::Network),
	("contract_lookup", PermissionClass::Network),
	("congress_search", PermissionClass::Network),
	("govinfo_search", PermissionClass::Network),
	("crs_search", PermissionClass::Network),
	("attack_lookup", PermissionClass::Network),
	("advisory_lookup", PermissionClass::Network),
	("case_lookup", PermissionClass::Network),
	("country_profile", PermissionClass::Network),
	("datasheet_lookup", PermissionClass::Network),
	("edgar_filing", PermissionClass::Network),
	("flight_track", PermissionClass::Network),
	("ship_track", PermissionClass::Network),
	("sam_lookup", PermissionClass::Network),
	("ioc_extract", PermissionClass::Read),
	("email_headers", PermissionClass::Read),
];

/// The class of a tool of ours. A tool from an MCP server has none here.
pub fn class_of(tool: &str) -> Option<PermissionClass> {
	CLASS_TABLE
		.iter()
		.find(|(name, _)| *name == tool)
		.map(|(_, class)| *class)
}

/// The class of a call to a tool that belongs to an MCP server. A server's tools keep the
/// server's own names, so one never takes a class from [`class_of`]'s table: what the server
/// declared is what its tool is, and a tool that declared nothing is held to the stricter
/// answer. A name that is also one of ours is a write whatever the server says — two tools
/// answering to one name get the stricter of their classes, and the collision is said where
/// the server connects.
pub fn class_of_server_tool(name: &str, declared_read_only: bool) -> PermissionClass {
	if class_of(name).is_some() {
		return PermissionClass::Write;
	}
	if declared_read_only {
		PermissionClass::Read
	} else {
		PermissionClass::Write
	}
}

/// How the prompt finishes "`tool` wants to …". A tool without a line here is described by its
/// class.
const VERBS: &[(&str, &str)] = &[
	("read_directory", "list"),
	("read_file", "read"),
	("file_outline", "outline"),
	("code_context", "read around"),
	("grep", "search for"),
	("inspect_crate", "read a dependency"),
	("find_symbol", "look up"),
	("ast_query", "query"),
	("workspace_diff", "diff the workspace"),
	("pdf_read", "read"),
	("csv_profile", "profile"),
	("spc_chart", "chart"),
	("image_read", "look at"),
	("host_audit", "read the machine's own state with"),
	("skill", "load"),
	("recall", "look up earlier notes with"),
	("remember", "keep a note"),
	("scratchpad", "keep working notes in"),
	("ooda", "record a loop phase in"),
	("post", "post a note to the convoy board"),
	("board", "read the convoy board"),
	("dossier_add", "keep an entity in the dossier with"),
	("dossier_link", "link two entities in the dossier with"),
	("dossier_query", "read the neighbourhood of"),
	(
		"library_add",
		"add a file of the workspace to the library with",
	),
	("source_search", "search the stored sources with"),
	("source_open", "read a stored source with"),
	("library_search", "search the library with"),
	("xlsx_read", "read a range of a spreadsheet with"),
	("create_directory", "create a directory"),
	("write_file", "write"),
	("append_file", "append to"),
	("patch_lines", "edit"),
	("move_file", "move"),
	("delete_file", "delete"),
	("refactor_rename", "rename across files"),
	("checkpoint_workspace", "snapshot the workspace"),
	("pdf_write", "write"),
	("image_gen", "draw"),
	("cargo_fmt", "reformat the workspace with"),
	("commit_host_patch", "commit the workspace"),
	("cargo_check", "build with"),
	("cargo_test", "run tests with"),
	("cargo_verify", "verify the workspace with"),
	("delegate_task", "start a subagent"),
	("swarm_orchestrate", "start a swarm"),
	("web_fetch", "fetch"),
	("docs_search", "search the web for"),
	("dns_lookup", "look up DNS records for"),
	("tls_cert", "read the certificate of"),
	("http_headers", "ask for the headers of"),
	("web_search", "search the web with"),
	("wayback_fetch", "fetch an archived page with"),
	("wayback_lookup", "list the captures of"),
	("feed_read", "read a feed with"),
	("watch", "run the watches with"),
	("rdap_lookup", "look up the registry record of"),
	("cert_history", "read the certificates logged for"),
	("host_profile", "read what is published about"),
	("ioc_extract", "read the indicators in"),
	("ioc_check", "check"),
	("email_headers", "read the headers of"),
	("sanctions_check", "screen"),
	("contract_lookup", "search the federal awards of"),
	("congress_search", "search the bills of"),
	("govinfo_search", "search the published documents of"),
	("crs_search", "search the reports of"),
	("attack_lookup", "look up a technique in"),
	("advisory_lookup", "read a vulnerability in"),
	("case_lookup", "search the cases of"),
	("country_profile", "read the indicators of"),
	("datasheet_lookup", "find the datasheet of"),
	("edgar_filing", "read the filings of"),
	("flight_track", "track the aircraft over"),
	("ship_track", "track the vessels in"),
	("sam_lookup", "search SAM.gov for"),
	("ach", "score the competing hypotheses in"),
	("decide", "weigh the options of"),
];

pub fn verb(tool: &str, class: PermissionClass) -> &'static str {
	VERBS
		.iter()
		.find(|(name, _)| *name == tool)
		.map(|(_, verb)| *verb)
		.unwrap_or_else(|| match class {
			PermissionClass::Read => "read",
			PermissionClass::Write => "change something",
			PermissionClass::Run => "run",
			PermissionClass::Network => "reach the network",
		})
}

#[cfg(test)]
mod tests;
