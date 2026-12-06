//! Core swarm types: orchestrator mode, role taxonomy, runtime configuration, and depth limits.

pub(crate) use super::tool_exposure;
pub(crate) use crate::loop_v1::base::{
	MAX_SWARM_DEPTH_CEILING, OrchestratorMode, SwarmConfig, SwarmRole,
};
