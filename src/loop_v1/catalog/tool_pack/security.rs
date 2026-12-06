//! The security packs: the cyber review of a codebase and host, and the blue team's audit of the machine.

/// A cyber review adds the code under review, the lookups that show what a host exposes, and
/// what the public sources say of an indicator.
pub(super) const CYBER_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"csv_profile",
	"dns_lookup",
	"tls_cert",
	"http_headers",
	"host_profile",
	"ioc_check",
	"web_fetch",
	"docs_search",
	"source_search",
	"source_open",
	"attack_lookup",
	"advisory_lookup",
	"shell",
	"escalate_blocker",
];

/// A machine read for what should not be on it: the read-only audit of the host itself, the
/// lookups that say what a finding matches, the public web beside it, and a scanner command
/// behind the user's approval.
pub(super) const BLUE_TEAM_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"grep",
	"host_audit",
	"advisory_lookup",
	"attack_lookup",
	"ioc_extract",
	"ioc_check",
	"web_search",
	"web_fetch",
	"docs_search",
	"pdf_read",
	"csv_profile",
	"source_search",
	"source_open",
	"shell",
	"escalate_blocker",
];
