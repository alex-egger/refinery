//! Unified orchestrator-facing control tool for Git-native Convoys and worktrees.

mod args;
mod dispatch;
mod render;
mod schema;

pub use self::args::SwarmOrchestrateArgs;
pub(crate) use self::dispatch::execute_swarm_action_json;
pub(super) use self::render::render_convoy;
pub use self::schema::SwarmOrchestrate;

#[cfg(test)]
use rig::tool::Tool;

#[cfg(test)]
use self::dispatch::guard_mayor_only_actions;
#[cfg(test)]
use crate::swarm::convoy::ConvoyTaskSpec;
#[cfg(test)]
use serde_json::json;

#[cfg(test)]
mod tests;
