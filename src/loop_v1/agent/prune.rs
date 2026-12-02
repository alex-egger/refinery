//! Context-window optimization: intelligent tombstoning of superseded & stale tool outputs.
//!
//! Replaces bloated tool results from older conversation turns with compact tombstones,
//! preserving user prompts, assistant thoughts, tool call specifications, and the latest
//! $N$ tool results while cutting LLM token costs by 40–70% on long sessions.
//!
//! Thin facade over focused submodules; re-exports preserve the paths used by callers.

mod analysis;
mod config;
mod engine;
mod protect;
mod render;
mod stats;

#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub(crate) use self::analysis::{
	ContextTokenBreakdown, analyze_context_tokens, estimate_messages_tokens,
	json_serialized_len,
};
#[allow(unused_imports)]
pub(crate) use self::config::{
	CompactionConfig, CompactionMode, CompactionRuntime, DEFAULT_KEEP_TOOL_TURNS,
	GLOBAL_COMPACTION, PRUNE_CHAR_THRESHOLD, PruneOptions, TombstoneStyle,
};
#[allow(unused_imports)]
pub(crate) use self::engine::{
	estimate_prune_savings, prune_messages_in_place_with_options, prune_messages_with_options,
};
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use self::engine::{prune_messages, prune_messages_in_place};
#[allow(unused_imports)]
pub(crate) use self::stats::PruneStats;
