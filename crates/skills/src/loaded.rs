//! What the run has loaded: the names in order, and the pending request to rebuild.

use std::sync::{LazyLock, RwLock, RwLockWriteGuard};

use super::discovery::find;
use super::skill::Skill;

// ---------------------------------------------------------------------------------------
// What the run has loaded
// ---------------------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Loaded {
	/// In the order they were loaded.
	names: Vec<String>,
	/// A skill was loaded since the agent was last built.
	rebuild: bool,
}

static LOADED: LazyLock<RwLock<Loaded>> = LazyLock::new(|| RwLock::new(Loaded::default()));

fn loaded() -> RwLockWriteGuard<'static, Loaded> {
	LOADED.write().unwrap_or_else(|error| error.into_inner())
}

pub fn loaded_names() -> Vec<String> {
	LOADED
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.names
		.clone()
}

/// Remember `skill` as loaded, and ask for the agent to be built again so its instructions carry it.
pub(crate) fn mark_loaded(skill: &Skill) {
	let mut state = loaded();
	if !state.names.iter().any(|name| name == &skill.name) {
		state.names.push(skill.name.clone());
	}
	state.rebuild = true;
}

/// Whether a skill was loaded since the agent was last built.
pub fn rebuild_requested() -> bool {
	LOADED
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.rebuild
}

/// Take the request; the caller is about to build the agent again.
pub fn take_rebuild_request() -> bool {
	std::mem::take(&mut loaded().rebuild)
}

/// A skill that was loaded and then removed from the disk is not carried any more.
pub(super) fn forget_missing(skills: &[Skill]) {
	loaded().names.retain(|name| find(skills, name).is_some());
}

#[cfg(any(test, feature = "test-support"))]
pub fn reset_for_tests() {
	*loaded() = Loaded::default();
}
