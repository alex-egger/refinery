//! `rustc` JSON diagnostic parser, `(severity, code, file)` grouping, live `LINE#HASH` anchors,
//! bounded panic/failure summaries, and complete-output overflow log pointers.
//!
//! Submodules:
//! - [`parse`]: The `rustc` NDJSON diagnostic parser and `cargo test` output extraction.
//! - [`output`]: Badges, bounded output, overflow logs, and the composed check output.

mod output;
mod parse;

pub use output::verify_output_is_green;

#[cfg(test)]
pub(super) use output::format_check_output;
pub(super) use output::{
	MAX_TEST_OUTPUT_CHARS, append_bounded_diagnostics_tracked, append_overflow_pointer,
	failed_verify_badge, format_check_output_with_overflow, persist_overflow_output,
	targeted_verify_badge, truncate_middle_tracked, verify_badge,
};
pub(super) use parse::{
	ParsedCheckReport, TestRunSummary, extract_failed_test_names,
	extract_panic_anchors_summary, parse_cargo_json_diagnostics, parse_test_summary,
};
