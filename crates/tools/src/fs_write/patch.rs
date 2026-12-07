//! Strongly-typed `patch_lines` tool (`EditOp`, `LineEdit`, atomic hunk application, and preview).
//!
//! One concern a file: the edit spec under [`edit`], the tool under [`tool`], applying the
//! edits and building the preview under [`apply`], and the tests beside them under `tests`.

mod apply;
mod edit;
#[cfg(test)]
mod tests;
mod tool;

pub(super) use apply::{PatchOutcome, build_post_edit_preview};
pub use tool::PatchLines;
