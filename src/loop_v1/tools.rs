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
//! - [`decide`]: a decision weighed in the file — its options, its criteria and their
//!   weights, a score per pair with its reason, the register and the points (`decide`).
//! - [`host_audit`]: this host telling on itself, layer by layer, read-only (`host_audit`).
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
//! - [`registry`]: the one list of the native tools, written once, and what it derives:
//!   the root names, the schema byte table, and the root server.
//! - [`root_set`]: which tools a session is offered: the Standard and Mayor ceilings and
//!   the root allowlists.
//! - [`tool_registry`]: [`ToolRegistry`], its MCP connections, and the workspace status
//!   helpers the UI reads.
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
#[path = "base/dates.rs"]
mod dates;
pub(crate) mod decide;
pub(crate) mod delegate;
pub(crate) mod diff;
mod feeds;
mod find_symbol;
pub(crate) mod fs_read;
mod fs_write;
pub(crate) mod grep;
mod host_audit;
mod host_patch;
mod http;
pub(crate) mod image_gen;
pub(crate) mod image_read;
mod inspect_crate;
pub(crate) mod ioc;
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
#[macro_use]
mod registry;
mod root_set;
mod rss;
mod sam;
mod sanctions;
mod search;
pub(crate) mod shell;
mod spc;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_workflow;
mod tool_pack;
mod tool_registry;
pub(crate) mod watch;
mod wayback;
mod web;
pub(crate) mod workspace;
mod xml;

/// The date of a count of days, for the memory file's timestamps.
pub(crate) use osint::civil_from_days;

pub(crate) use registry::NATIVE_TOOL_COUNT;
#[cfg(test)]
pub(super) use registry::root_tool_server;
#[cfg(test)]
pub(crate) use registry::{ROOT_NATIVE_TOOL_NAMES, native_tool_schema_bytes};
#[cfg(test)]
pub(super) use root_set::GIT_REQUIRED_TOOL_NAMES;
#[cfg(test)]
pub(crate) use root_set::{MAYOR_NATIVE_TOOL_NAMES, root_allowed_tool_names};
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
