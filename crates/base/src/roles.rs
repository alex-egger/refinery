//! The role table: the specialist list, the role enum and its parsing, and what a delegated
//! launch accepts as a role.

mod live;
pub mod role_launch;
pub mod specialists;
mod types;
pub use live::{local_orchestration_enabled, swarm_config_snapshot, update_swarm_config};
pub use specialists::specialist_role_for_skill;
pub use types::{
	MAX_SWARM_DEPTH_CEILING, OrchestratorMode, ShellGrant, SwarmConfig, SwarmRole,
	SwarmRunConfig,
};
