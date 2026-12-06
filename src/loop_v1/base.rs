//! The base everything else is built on: paths, model types, build provenance, retries, and
//! the role table.

pub(crate) mod base64;
pub(crate) mod build_info;
pub(crate) mod llm_retry;
pub(crate) mod paths;
mod roles;
pub(crate) mod zip;
pub(crate) use roles::{
	MAX_SWARM_DEPTH_CEILING, OrchestratorMode, SwarmConfig, SwarmRole, role_launch,
	specialists,
};
