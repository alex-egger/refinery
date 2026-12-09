//! ProofPatch: typed change contracts, evidence reports, and deterministic RSI contract benches.
//!
//! This module deliberately does not implement a second scheduler or claim that a worker
//! completed a verified patch. It compiles into the existing Convoy/Refinery lifecycle.

mod bench;
mod cli;
mod evidence;
mod io;
mod spec;

pub use cli::run_proofpatch_cli;
pub use spec::{
	CHANGE_SPEC_SCHEMA_VERSION, ChangeSpec, compile_change_spec, parse_change_spec,
};

#[cfg(test)]
mod tests;
pub(crate) fn load_change_spec(raw_path: &str) -> Result<ChangeSpec, String> {
	let root = io::current_root()?;
	let raw = io::read_bounded_regular(&root, raw_path)?;
	parse_change_spec(&raw)
}
