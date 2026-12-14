//! The general and technical roles' packs: the orchestration tiers, the analysts, the collectors, and the code reviews.

// Orders mirror the pre-compiler registries exactly (lead.rs and tools.rs).
pub(super) const LEAD_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	CODE_READ,
	"find_symbol",
	"delegate_task",
	"swarm_orchestrate",
	"ask_worker",
	"escalate_blocker",
	WEB,
	"pdf_read",
];

pub(super) const POLECAT_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	CODE_READ,
	"inspect_crate",
	"find_symbol",
	"ast_query",
	"write_file",
	"patch_lines",
	"move_file",
	"delete_file",
	"refactor_rename",
	"cargo_verify",
	"workspace_diff",
	WEB,
	"pdf_read",
	"pdf_write",
	"escalate_blocker",
];

pub(super) const RESEARCH_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	CODE_READ,
	"find_symbol",
	"inspect_crate",
	WEB,
	"pdf_read",
	"escalate_blocker",
];

// The specialists are read-only leaves that run a script or look a host up, so each carries
// `shell`: a subagent's command waits for the user's approval in the same way the root's does.
pub(super) const ANALYST_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"grep",
	"csv_profile",
	"web_fetch",
	SOURCES,
	"xlsx_read",
	SHELL_ESCALATE,
];

pub(super) const QUANT_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"grep",
	"csv_profile",
	WEB_SOURCES,
	"xlsx_read",
	"spc_chart",
	SHELL_ESCALATE,
];

/// A line's production data gets what prices get.
pub(super) const MANUFACTURING_TOOLS: &[&str] = QUANT_TOOLS;

pub(super) const OSINT_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"web_search",
	WEB,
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
	"pdf_read",
	SOURCES,
	"flight_track",
	"ship_track",
	SHELL_ESCALATE,
];

/// The books: a ledger, a workbook, a statement, a filing at the SEC, and a script over the
/// numbers.
pub(super) const CFO_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"grep",
	TABLES,
	"pdf_read",
	"edgar_filing",
	WEB_SOURCES,
	SHELL_ESCALATE,
];

/// A collector searches, reads and keeps. Nothing here writes to the workspace.
pub(super) const COLLECTOR_TOOLS: &[&str] = pack![
	RUN_MEMORY,
	NOTES,
	BOARD,
	"read_directory",
	"web_search",
	"web_fetch",
	"wayback_fetch",
	"wayback_lookup",
	"feed_read",
	SOURCES,
	"library_search",
	"pdf_read",
	TABLES,
	SHELL_ESCALATE,
];

/// A Rust crate read and checked: the code tools, the compiler and the tests, a command,
/// and the reference.
pub(super) const RUST_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	CODE_READ,
	"find_symbol",
	"ast_query",
	"inspect_crate",
	"cargo_check",
	"cargo_test",
	WEB_SOURCES,
	SHELL_ESCALATE,
];

/// A Python project read and checked: the files, a command for the linters and the tests,
/// and the documentation.
pub(super) const PYTHON_TOOLS: &[&str] = pack![
	RUN_MEMORY,
	NOTES,
	BOARD,
	FILESYSTEM,
	CODE_READ,
	WEB_SOURCES,
	SHELL_ESCALATE,
];

/// Who is paid into doing what, and a campaign as the record describes it: the filings, the
/// awards and a table of one's own, a mail's headers and its indicators, and the ATT&CK
/// techniques the pattern names.
pub(super) const INCENTIVES_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"grep",
	TABLES,
	"pdf_read",
	"email_headers",
	"attack_lookup",
	"ioc_extract",
	"ioc_check",
	"web_search",
	WEB,
	"wayback_fetch",
	SOURCES,
	"library_search",
	"contract_lookup",
	"congress_search",
	"crs_search",
	SHELL_ESCALATE,
];

/// A problem taken apart to what must hold: the code-reading tools, the compiler and the
/// suite, a script behind the user's approval, and the documentation.
pub(super) const FIRST_PRINCIPLES_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	CODE_READ,
	"find_symbol",
	"ast_query",
	"inspect_crate",
	"cargo_check",
	"cargo_test",
	WEB,
	"web_search",
	SOURCES,
	"library_search",
	SHELL_ESCALATE,
];
