//! The security packs: the cyber review of a codebase and host, and the blue team's audit of the machine.

/// A cyber review adds the code under review, the lookups that show what a host exposes, and
/// what the public sources say of an indicator.
pub(super) const CYBER_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"grep",
	"csv_profile",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"host_profile",
	"ioc_check",
	WEB_SOURCES,
	"attack_lookup",
	"advisory_lookup",
	SHELL_ESCALATE,
];

/// A machine read for what should not be on it: the read-only audit of the host itself, the
/// lookups that say what a finding matches, the public web beside it, and a scanner command
/// behind the user's approval.
pub(super) const BLUE_TEAM_TOOLS: &[&str] = pack![
	FILESYSTEM,
	RUN_MEMORY,
	NOTES,
	BOARD,
	"grep",
	"host_audit",
	"advisory_lookup",
	"attack_lookup",
	"ioc_extract",
	"ioc_check",
	"web_search",
	WEB,
	"pdf_read",
	"csv_profile",
	SOURCES,
	SHELL_ESCALATE,
];
