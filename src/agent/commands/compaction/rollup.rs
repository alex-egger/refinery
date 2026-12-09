//! Construction and parsing of `[Context Rollup]` summary messages.
//!
//! Submodules:
//! - [`parse`]: reading a rollup that is already in the transcript.
//! - [`facts`]: what the evicted messages add up to.
//! - [`render`]: the message text those facts are written out as.

use rig::message::Message;

mod facts;
mod parse;
mod render;

use facts::RollupFacts;

/// The `[Context Rollup]` message that stands in for `evicted`, or `None` when nothing was
/// evicted. A compact rollup keeps less of each list than a full one.
pub(super) fn build_compaction_rollup(
	evicted: &[Message],
	compact_rollup: bool,
) -> Option<String> {
	if evicted.is_empty() {
		return None;
	}
	let facts = RollupFacts::from_evicted(evicted, compact_rollup);
	Some(render::render_rollup(&facts, compact_rollup))
}
