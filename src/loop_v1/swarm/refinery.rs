//! Deterministic Bors-style Git merge queue with halving failure bisection (`refinery`).
//!
//! Operates inside a dedicated `.loop-worktrees/_refinery` Git worktree:
//! 1. Speculatively merges a batch of `loop/task-*` branches onto the workspace `HEAD`.
//! 2. Runs Cargo verification (`cargo fmt` + `cargo check --all-targets` + `cargo test`) once for the batch.
//! 3. Fast-forwards the main workspace branch to the verified commit and prunes merged task worktrees.
//! 4. On batch verification failure, splits candidates into halves and verifies each half so all
//!    healthy branches land and the exact breaking branch(es) are isolated with `LINE#HASH`
//!    diagnostics. Each branch is verified once per partition pass; this is *not* an `O(log N)`
//!    number of verifier invocations.
//!
//! A versioned, atomically replaced JSON journal in `<git-common-dir>/loop/refinery.json` records
//! every phase transition (Integrating → Verified → Rejected/Landed), and a per-batch OS file lock
//! keeps a second Refinery process from mutating the same repository concurrently.
//!
//! Submodules:
//! - [`types`]: candidate/outcome data and verifier callback signature.
//! - [`verifier`]: default Cargo verification callback.
//! - [`git`]: merge and auto-format commit helpers.
//! - [`integration`]: speculative merge and halving failure bisection.
//! - [`host`]: guarded host fast-forward, pruning, and outcome summaries.
//! - [`journal`]: durable journal and process-scoped OS lock.
//! - [`recovery`]: deterministic recovery on explicit subsequent calls.
//! - [`batch`]: batch orchestration, guards, and acceptance gating.

mod batch;
mod git;
mod host;
mod integration;
mod journal;
mod recovery;
mod types;
mod verifier;

#[cfg(test)]
mod tests;

pub use batch::run_refinery_batch;
// Kept crate-visible for in-crate verifier injection (including integration tests).
#[allow(unused_imports)]
pub(crate) use batch::run_refinery_with_verifier;
pub(super) use types::VerifyFn;
pub use types::{RefineryCandidate, RefineryOutcome};
