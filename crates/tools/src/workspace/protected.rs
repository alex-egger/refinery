//! Paths a delegated task may never write, whatever its `owns` scope says.
//!
//! These are the harness's own verification apparatus: the gate that decides whether a
//! self-generated change lands, and the tool ceilings that bound what a worker can call. A
//! swarm that can rewrite them can quietly weaken the check that constrains it, so the denial
//! sits below the task scope rather than inside it. The interactive root session runs outside a
//! task workspace and is unaffected.

/// Exact repo-relative files a delegated task may never write.
const PROTECTED_FILES: &[&str] = &[
	".gitignore",
	"justfile",
	"src/system.md",
	"src/local_system.md",
	"src/mayor_system.md",
	"src/swarm/refinery.rs",
	"src/swarm/refinery_guards.rs",
	"src/swarm/host_patch.rs",
	"src/swarm/tool_exposure.rs",
	"src/catalog/profiles.rs",
	"src/catalog/root_set.rs",
	"src/catalog/tool_pack.rs",
	"crates/tools/src/workspace/verify.rs",
	// The list itself: a task that could edit it could empty it.
	"crates/tools/src/workspace/protected.rs",
];

/// Repo-relative directories a delegated task may never write inside.
const PROTECTED_DIRS: &[&str] = &[
	".github/workflows",
	"src/swarm/refinery",
	"src/swarm/refinery_guards",
	"crates/tools/src/cargo",
];

/// Whether `rel` is part of the harness's own verification apparatus.
pub fn is_protected_rel(rel: &str) -> bool {
	let normalized = rel.trim().trim_start_matches("./").replace('\\', "/");
	let normalized = normalized.trim_end_matches('/');
	if PROTECTED_FILES.contains(&normalized) {
		return true;
	}
	PROTECTED_DIRS
		.iter()
		.any(|dir| normalized == *dir || normalized.starts_with(&format!("{dir}/")))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_verification_apparatus_is_protected_and_ordinary_source_is_not() {
		for path in [
			".gitignore",
			"justfile",
			"src/system.md",
			"src/local_system.md",
			"src/swarm/refinery.rs",
			"src/swarm/refinery/batch.rs",
			"src/swarm/refinery_guards.rs",
			"src/swarm/refinery_guards/host.rs",
			"src/swarm/host_patch.rs",
			"src/swarm/tool_exposure.rs",
			"src/catalog/profiles.rs",
			".github/workflows/ci.yml",
			"crates/tools/src/cargo/verify.rs",
			"crates/tools/src/workspace/verify.rs",
			"crates/tools/src/workspace/protected.rs",
		] {
			assert!(is_protected_rel(path), "{path} must be protected");
		}
		for path in [
			"src/agent/session.rs",
			"src/swarm/convoy/ops.rs",
			"src/swarm/refinery_guards_extra.rs",
			"crates/tools/src/fs_read.rs",
			"crates/tools/src/cargo_helpers.rs",
			"docs/SWARM.md",
			"",
		] {
			assert!(!is_protected_rel(path), "{path} must stay writable");
		}
	}
}
