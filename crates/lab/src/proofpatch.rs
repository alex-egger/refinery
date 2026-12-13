//! ProofPatch: evidence reports over the swarm's change contracts, the `refinery proofpatch`
//! command, and deterministic contract benches.
//!
//! This module deliberately does not implement a second scheduler or claim that a worker
//! completed a verified patch. It compiles into the existing Convoy/Refinery lifecycle.

mod bench;
mod cli;
mod evidence;

pub use cli::run_proofpatch_cli;

#[cfg(test)]
mod tests;
