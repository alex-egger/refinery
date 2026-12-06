//! Compaction, pruning and context-rollup helpers for `/compact` and `/prune`.
//!
//! Thin facade over the focused submodules; re-exports preserve the paths used by
//! the command dispatcher and its tests.

mod execution;
mod handlers;
mod profile;
mod rollup;

#[cfg(test)]
pub(in crate::loop_v1::agent) use self::execution::compact_messages_safely;
#[cfg(test)]
pub(in crate::loop_v1::agent) use self::execution::compact_to_token_target;
pub(in crate::loop_v1::agent) use self::{
	execution::compact_messages_with_rollup_style,
	handlers::{handle_compact_command, handle_prune_command},
};
#[cfg(test)]
pub(super) use self::{execution::is_clean_user_turn_start, profile::parse_token_count};
