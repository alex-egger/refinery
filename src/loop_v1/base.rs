//! The base everything else is built on: paths, model types, build provenance, retries, and
//! the role table.

mod autonomy;
pub(crate) use autonomy::AutonomyEnvelope;

pub(crate) mod base64;
pub(crate) mod build_info;
mod cache_dir;
pub(crate) use cache_dir::cache_dir;
mod json;
pub(crate) use json::json_serialized_len;
pub(crate) mod llm_retry;
mod model_spec;
pub(crate) use model_spec::{
	ANTHROPIC_DEFAULT_MODEL, ANTHROPIC_MODELS, CHEAP_MODEL, DEFAULT_MODEL, GLM_5_3,
	LOCAL_MODEL, ModelSpec, OPENAI_DEFAULT_MODEL, OPENAI_MODELS,
};
pub(crate) mod paths;
mod roles;
pub(crate) use roles::{
	MAX_SWARM_DEPTH_CEILING, OrchestratorMode, SwarmConfig, SwarmRole, role_launch,
	specialists,
};
mod usage;
pub(crate) use usage::TurnUsageSummary;
mod workspace;
pub(crate) mod zip;
pub(crate) use workspace::WORKSPACE_ROOT;
