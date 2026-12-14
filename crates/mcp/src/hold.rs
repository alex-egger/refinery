//! The servers that wait for the user's ok before their first start in a run: the ones the
//! workspace's own configuration brought. A repository is something a session can arrive at by
//! `git clone`, and its `.env.toml` asks for a command to be run — at boot when `[mcp] lazy =
//! false`, and at the first `/mcp on` otherwise — so a server from that file is held here until
//! the user names it. The user's own configuration and the built-in set are never held.

use std::{collections::BTreeMap, sync::RwLock};

use refinery_base::mcp::spec::{McpOrigin, McpServerSpec};

use crate::sanitize_id;

/// The servers still held, by their sanitized id. Allowed ones are taken out, so the map is
/// what waits, and [`needs_approval`] reads it instead of keeping a second list of what was
/// allowed.
static HELD: RwLock<BTreeMap<String, McpServerSpec>> = RwLock::new(BTreeMap::new());

/// Hold every server of the project's own configuration that is not disabled, replacing what
/// this process held before. Called once at boot, before anything can connect.
pub fn install(specs: &[McpServerSpec]) {
	let held = specs
		.iter()
		.filter(|spec| spec.origin == McpOrigin::Project && !spec.disabled)
		.map(|spec| (sanitize_id(&spec.name), spec.clone()))
		.collect();
	*HELD.write().unwrap_or_else(|error| error.into_inner()) = held;
}

/// Whether a server still waits for the user's ok: one the workspace's own configuration
/// brought, and not allowed in this run yet.
pub fn needs_approval(spec: &McpServerSpec) -> bool {
	if spec.origin != McpOrigin::Project {
		return false;
	}
	HELD.read()
		.unwrap_or_else(|error| error.into_inner())
		.contains_key(&sanitize_id(&spec.name))
}

/// The specs still held, sorted by name.
pub fn held() -> Vec<McpServerSpec> {
	HELD.read()
		.unwrap_or_else(|error| error.into_inner())
		.values()
		.cloned()
		.collect()
}

/// Allow `target` — a server's name, or `*` for every held one — for the rest of this run, and
/// return what became allowed, so the session can say what it is about to start.
pub fn allow(target: &str) -> Vec<McpServerSpec> {
	let target = target.trim();
	let all = target.is_empty() || matches!(target, "*" | "all");
	let wanted = sanitize_id(target);
	let mut held = HELD.write().unwrap_or_else(|error| error.into_inner());
	let ids = held
		.keys()
		.filter(|id| {
			all || id.as_str() == wanted.as_str() || held[id.as_str()].name.as_ref() == target
		})
		.cloned()
		.collect::<Vec<_>>();
	ids.into_iter().filter_map(|id| held.remove(&id)).collect()
}

/// What the session asks before a held server starts: its name, its whole command, and how it
/// is allowed for this run.
pub fn question(spec: &McpServerSpec) -> String {
	format!(
		"this project's .env.toml asks to run '{}' as `{}`; /mcp allow {} starts it for this run",
		spec.name, spec.command, spec.name
	)
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
	HELD.write()
		.unwrap_or_else(|error| error.into_inner())
		.clear();
}

/// The caller holds [`TURN`] from before it changes what is held until after it has read it.
/// The map is one process-wide piece of state, and the tests that change it take turns, the
/// way the tests of the run's keys do.
#[cfg(test)]
pub(crate) static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests;
