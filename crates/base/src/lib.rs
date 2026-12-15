#![forbid(unsafe_code)]

//! The base everything else is built on: paths, model types, build provenance, retries, the
//! one error type, and the role table.

/// A future behind a trait object, for an async body that other crates await.
///
/// The compiler compiles an async body again in every crate that awaits it. A crate that hands
/// the body out through this type, from a function that is not itself `async`, keeps the only
/// copy of it: its callers hold a trait object and compile nothing.
///
/// A function of one crate that another awaits keeps its name and returns this type, and its
/// body lives in a private `async fn` beside it, named for the function with `_chain` added.
/// A tool's `call` is given the same shape by [`tool_chain!`].
pub type BoxedFuture<'a, T> =
	std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// The cryptography provider every TLS connection in this build uses: `aws-lc-rs`, the one
/// rustls leads with and the only one of its two that supports post-quantum key exchange. The
/// crate builds its TLS on it (see `Cargo.toml`).
pub fn tls_provider() -> rustls::crypto::CryptoProvider {
	rustls::crypto::aws_lc_rs::default_provider()
}

/// Make [`tls_provider`] the process-wide one. Every HTTP client, rig's included, needs the
/// provider installed before it is built. Idempotent; `main` calls it, and so does every place
/// that builds a client.
pub fn install_tls_provider() {
	let _ = tls_provider().install_default();
}

mod autonomy;
pub use autonomy::AutonomyEnvelope;

pub mod base64;
pub(crate) mod budget;
pub use budget::accounting;
pub use budget::config;
pub mod build_info;
mod cache_dir;
pub use cache_dir::cache_dir;
pub mod compaction;
pub mod dates;
pub mod dotenv;
/// The one type a failure comes back as, its kinds, and the way an error is kept under a
/// sentence that says what was being done.
pub mod error;
pub use error::{AnyError, Error, ErrorKind, Result};
mod hash;
pub use hash::{Digest, Sha256, sha256, sha256_hex};
mod json;
pub use json::json_serialized_len;
pub mod keys;
pub mod llm_retry;
pub mod local;
mod model_spec;
pub use model_spec::{
	ANTHROPIC_DEFAULT_MODEL, ANTHROPIC_MODELS, CHEAP_MODEL, DEFAULT_MODEL, GLM_5_3,
	LOCAL_MODEL, ModelSpec, OPENAI_DEFAULT_MODEL, OPENAI_MODELS,
};
pub mod mcp;
pub use mcp::spec;
pub mod out;
pub mod paths;
mod roles;
pub use roles::{
	MAX_SWARM_DEPTH_CEILING, OrchestratorMode, ShellGrant, SwarmConfig, SwarmRole,
	SwarmRunConfig, local_orchestration_enabled, role_launch, specialist_role_for_skill,
	specialists, swarm_config_snapshot, update_swarm_config,
};
pub mod session;
pub mod shipped;
pub use shipped::{BUGS, invariant, shipped_pattern};
mod tool_class;
pub use tool_class::{
	CLASSES, Group, PermissionClass, SHELL, class_of, class_of_server_tool, verb,
};
pub mod tool_cost;
pub use tool_cost::ToolCostUsd;
mod tool_impl;
mod usage;
pub use usage::TurnUsageSummary;
pub mod verbosity;
pub mod witness;
pub mod workspace;
pub use workspace::WORKSPACE_ROOT;
pub mod zip;
