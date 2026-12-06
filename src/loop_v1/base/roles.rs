//! The role table: the specialist list, the role enum and its parsing, and what a delegated
//! launch accepts as a role.

pub(crate) mod role_launch;
pub(crate) mod specialists;
mod types;
pub(crate) use types::{MAX_SWARM_DEPTH_CEILING, OrchestratorMode, SwarmConfig, SwarmRole};
