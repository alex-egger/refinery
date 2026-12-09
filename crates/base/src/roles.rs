//! The role table: the specialist list, the role enum and its parsing, and what a delegated
//! launch accepts as a role.

pub mod role_launch;
pub mod specialists;
mod types;
pub use types::{
	MAX_SWARM_DEPTH_CEILING, OrchestratorMode, ShellGrant, SwarmConfig, SwarmRole,
	SwarmRunConfig,
};
