#![forbid(unsafe_code)]

//! The lab: what measures and contracts the harness from outside the interactive loop, on top of
//! the agent and the swarm.
//!
//! Submodules:
//! - [`mod@bench`]: Small, reproducible timings of the harness's own hot paths (`refinery bench`).
//! - [`loop_lab`]: The Loop Lab's schema, execution, evidence, and comparison (`refinery lab`,
//!   `refinery lab-agent`).
//! - [`proofpatch`]: Evidence reports over the swarm's change contracts, and deterministic
//!   contract benches (`refinery proofpatch`).

pub mod bench;
pub mod loop_lab;
pub mod proofpatch;
