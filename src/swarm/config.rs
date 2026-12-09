//! Global read/write accessors for the live [`SwarmConfig`] snapshot.

use std::sync::{LazyLock, RwLock};

use super::types::SwarmConfig;

pub(crate) static GLOBAL_SWARM_CONFIG: LazyLock<RwLock<SwarmConfig>> =
	LazyLock::new(|| RwLock::new(SwarmConfig::default()));

pub(crate) fn swarm_config_snapshot() -> SwarmConfig {
	GLOBAL_SWARM_CONFIG
		.read()
		.map(|g| g.clone())
		.unwrap_or_default()
}

/// Read one flag without cloning the whole config: tool filtering asks this once per tool
/// name, and a `SwarmConfig` clone carries several `Vec<String>` fields.
pub(crate) fn local_orchestration_enabled() -> bool {
	GLOBAL_SWARM_CONFIG
		.read()
		.map(|g| g.local_orchestration)
		.unwrap_or(false)
}

pub(crate) fn update_swarm_config<F: FnOnce(&mut SwarmConfig)>(f: F) -> SwarmConfig {
	let mut guard = GLOBAL_SWARM_CONFIG
		.write()
		.unwrap_or_else(|e| e.into_inner());
	f(&mut guard);
	*guard = guard.clone().sanitized();
	guard.clone()
}
