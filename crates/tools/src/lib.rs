#![forbid(unsafe_code)]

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
//! - [`data`]: a profile of a workspace CSV or TSV (`csv_profile`).
//! - [`osint`]: what a name publishes about itself (`dns_lookup`, `tls_cert`, `http_headers`).
//! - [`osint_lookup`]: who a name, a network and an address are registered to (`rdap_lookup`,
//!   `cert_history`, `host_profile`).
//! - [`ioc`]: the indicators a text names (`ioc_extract`) and what public sources publish about
//!   one (`ioc_check`).
//! - [`mail`]: what a mail's headers state (`email_headers`).
//! - [`sanctions`]: whether a name is on the OFAC or the UN list (`sanctions_check`).
//! - kept: a published file kept for a day under the cache, read whole before it is kept.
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
//! - [`host_audit`]: this host telling on itself, layer by layer, read-only (`host_audit`).
//! - [`search`]: the web through several sources (`web_search`).
//! - [`wayback`]: the Wayback Machine (`wayback_fetch`, `wayback_lookup`).
//! - [`rss`]: the items of a feed, each kept as a source (`feed_read`).
//! - [`watch`]: a feed, a page or a query read again on its own, with what is new kept
//!   (`watch`).
//! - [`library`]: files of the workspace kept as sources (`library_add`, `library_search`) and a
//!   window of a spreadsheet (`xlsx_read`).
//! - [`http`], xml and [`dates`]: what the tools that reach the web share.
//! - `memory::tools`: notes kept from earlier sessions (`recall`, `remember`), in
//!   [`refinery_memory`].
//! - `memory::dossier`: the entities a stored source states, and the relations one source
//!   states between them (`dossier_add`, `dossier_link`, `dossier_query`), in
//!   [`refinery_memory`].
//! - [`approval`]: what the user has been asked, and their answer, for a call that waits on them.
//! - [`permissions`]: what each tool does, and whether it asks before it runs.
//! - [`unattended`]: what an unattended run may execute through `shell` with nobody to ask.
//! - [`run_state`]: who a run's own state belongs to, and where a finished task's share is
//!   dropped.
//! - [`ooda`]: one caller's loop log for its run (`ooda`), read by task number for the
//!   steering tools.
//! - [`scratchpad`]: one caller's private working memory for its run (`scratchpad`).

pub mod ach;
pub mod advisory;
pub mod approval;
pub mod ast_query;
pub mod attack;
pub mod cargo;
pub mod checkpoint;
pub mod code_context;
pub mod country;
pub mod data;
pub mod data_env;
pub mod datasheet;
use refinery_base::dates;
pub mod diff;
pub mod feeds;
pub mod find_symbol;
pub mod fs_read;
pub mod fs_write;
pub mod grep;
pub mod host_audit;
pub mod http;
pub mod inspect_crate;
pub mod ioc;
mod kept;
pub mod library;
pub mod mail;
pub mod ooda;
pub mod osint;
pub mod osint_lookup;
pub mod outline;
pub mod pdf;
pub mod permissions;
pub mod process_tree;
pub mod public_record;
pub mod refactor;
pub mod rss;
pub mod run_state;
pub mod sam;
pub mod sanctions;
pub mod scratchpad;
pub mod search;
pub mod session;
pub mod shell;
pub mod spc;
#[cfg(test)]
mod tests_workflow;
pub mod unattended;
pub mod watch;
pub mod wayback;
pub mod web;
pub mod workspace;
mod xml;

/// The date of a count of days, for the memory file's timestamps.
pub use osint::civil_from_days;
