//! Paths a delegated task may never write, whatever its `owns` scope says, and — for every
//! session, the root's included — the git directory.
//!
//! The first kind are the harness's own verification apparatus: the gate that decides whether a
//! self-generated change lands, and the tool ceilings that bound what a worker can call. A
//! swarm that can rewrite them can quietly weaken the check that constrains it, so the denial
//! sits below the task scope rather than inside it. The interactive root session runs outside a
//! task workspace and is unaffected by them.
//!
//! The git directory is the second kind, and no session is above it: a model that could write
//! there could keep its own approval grant (`<git-common-dir>/loop/permissions.json`) or plant
//! a hook the harness's next commit runs. [`refuse_git_dir_write`] holds the line for every
//! mutation that resolves a workspace path.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use refinery_base::paths::CanonicalizeExt;
use rig::tool::ToolExecutionError;

use super::workspace_root;

/// Exact repo-relative files a delegated task may never write. Every path here is one the
/// crate split left in place; the test below fails when one stops being in the tree.
const PROTECTED_FILES: &[&str] = &[
	".gitignore",
	"justfile",
	// The three prompts, moved from `src/` by the crate split: they say what every session may
	// call, and a task that rewrote one would talk its own ceiling wider.
	"crates/agent/system.md",
	"crates/agent/local_system.md",
	"crates/swarm/mayor_system.md",
	// The Refinery, its guards, and the host patch and tool exposure checks beside them,
	// moved from `src/swarm/` by the crate split.
	"crates/swarm/src/refinery.rs",
	"crates/swarm/src/refinery_guards.rs",
	"crates/swarm/src/host_patch.rs",
	"crates/swarm/src/tool_exposure.rs",
	// The tool ceilings, moved from `src/catalog/` by the crate split, with the Mayor's tool
	// policy beside them.
	"crates/toolpack/src/profiles.rs",
	"crates/toolpack/src/root_set.rs",
	"crates/toolpack/src/tool_pack.rs",
	"crates/swarm/src/prompts.rs",
	// The verification gate in the agent, and the workspace state machine it works through.
	"crates/agent/src/verification.rs",
	"crates/tools/src/workspace/verify.rs",
	// The list itself: a task that could edit it could empty it.
	"crates/tools/src/workspace/protected.rs",
];

/// Repo-relative directories a delegated task may never write inside.
const PROTECTED_DIRS: &[&str] = &[
	".github/workflows",
	// The Refinery and its guards are modules now: the directories carry their parts.
	"crates/swarm/src/refinery",
	"crates/swarm/src/refinery_guards",
	// The per-domain tool lists the pack mounts.
	"crates/toolpack/src/tool_pack",
	// The cargo verification tools.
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

/// Whether a path component names the git directory, read without regard to case: a
/// filesystem that reads it the same way takes `.GIT` for `.git`, so the guard does too.
fn is_git_name(name: &OsStr) -> bool {
	name.to_str()
		.is_some_and(|name| name.eq_ignore_ascii_case(".git"))
}

/// Whether a resolved path under `root` lands in a git directory: the root's own `.git`, a
/// `.git` in any subdirectory (a nested repository or a submodule), or — in a linked worktree —
/// the real directory the `.git` pointer file names. Decided on the path as the resolver
/// resolved it, so `./.git`, `.git/./hooks` and `x/../.git/config` arrive here already spelled
/// the way the filesystem sees them, and a symlink into `.git` arrives as where it points.
fn in_git_dir(root: &Path, resolved: &Path) -> bool {
	let Ok(rel) = resolved.strip_prefix(root) else {
		return false;
	};
	if rel
		.components()
		.any(|component| is_git_name(component.as_os_str()))
	{
		return true;
	}
	git_dir_behind(root).is_some_and(|real| resolved == real || resolved.starts_with(&real))
}

/// The real git directory behind `root`, when there is one and it lies inside `root`: `.git` as
/// a directory, `.git` as a symlink, or — in a linked worktree — the directory the `gitdir:`
/// line of the `.git` pointer file names. `None` when nothing beyond the component name needs
/// protecting, which includes a pointer that names a directory outside the workspace: a path
/// there is already refused as outside the workspace.
fn git_dir_behind(root: &Path) -> Option<PathBuf> {
	let dot_git = root.join(".git");
	let meta = std::fs::symlink_metadata(&dot_git).ok()?;
	let real = if meta.is_dir() || meta.file_type().is_symlink() {
		dot_git.canonicalize_plain().ok()?
	} else {
		let text = std::fs::read_to_string(&dot_git).ok()?;
		let named = text
			.lines()
			.find_map(|line| line.trim().strip_prefix("gitdir:").map(str::trim))?;
		let named = Path::new(named);
		let joined = if named.is_absolute() {
			named.to_path_buf()
		} else {
			dot_git.parent()?.join(named)
		};
		joined.canonicalize_plain().ok()?
	};
	(real != root && real.starts_with(root)).then_some(real)
}

/// The workspace-relative spelling of `resolved`, forward slashes, and never an absolute host
/// path: a refusal is read by the model, which knows the workspace by its relative names.
fn rel_for_refusal(root: &Path, resolved: &Path) -> String {
	match resolved.strip_prefix(root) {
		Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
		Err(_) => resolved.file_name().map_or_else(
			|| ".".to_string(),
			|name| name.to_string_lossy().into_owned(),
		),
	}
}

/// One sentence for a refused git-directory write: it names the path relative to the workspace
/// root, says whose the directory is, and names the way to change it with the user's approval.
fn git_dir_refusal(rel: &str) -> ToolExecutionError {
	ToolExecutionError::permission_denied(format!(
		"write access to '{rel}' is denied: the git directory is git's and the harness's to \
		 write, and `shell` or the git tools are the way to change it with the user's approval"
	))
}

/// Refuse a model-driven write that would land inside the workspace's git directory — the
/// root's own, a nested repository's or submodule's, or the real directory a linked worktree's
/// `.git` pointer names. The interactive root session and a delegated task are held to it
/// alike; a path that reaches it through a symlink arrives resolved into it.
pub fn refuse_git_dir_write(resolved: &Path) -> Result<(), ToolExecutionError> {
	let root = workspace_root();
	if !in_git_dir(&root, resolved) {
		return Ok(());
	}
	Err(git_dir_refusal(&rel_for_refusal(&root, resolved)))
}

/// Refuse a write whose raw spelling reaches the git directory only when `\` is read as a
/// separator. The resolved path is checked by [`refuse_git_dir_write`]; a path quoted
/// Windows-style is checked here on its spelling, because `.git\config` is not the file the
/// caller that asks for it means, and refusing it is the safe side.
pub fn refuse_git_dir_alias(resolved: &Path, raw: &str) -> Result<(), ToolExecutionError> {
	if !reaches_git_dir_as_spelled(raw) {
		return Ok(());
	}
	let root = workspace_root();
	Err(git_dir_refusal(&rel_for_refusal(&root, resolved)))
}

/// Whether `raw`, read with `\` as a separator and reduced lexically, names a `.git` segment
/// anywhere. An absolute spelling starts over at its own root; staying inside the workspace has
/// already been held by the resolver.
fn reaches_git_dir_as_spelled(raw: &str) -> bool {
	let spelled = raw.replace('\\', "/");
	let mut segments: Vec<&OsStr> = Vec::new();
	for component in Path::new(&spelled).components() {
		match component {
			Component::CurDir => {}
			Component::ParentDir => {
				segments.pop();
			}
			Component::Normal(segment) => segments.push(segment),
			Component::RootDir | Component::Prefix(_) => segments.clear(),
		}
	}
	segments.iter().any(|segment| is_git_name(segment))
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use super::*;

	#[test]
	fn the_verification_apparatus_is_protected_and_ordinary_source_is_not() {
		for path in [
			".gitignore",
			"justfile",
			"crates/agent/system.md",
			"crates/agent/local_system.md",
			"crates/swarm/mayor_system.md",
			"crates/swarm/src/refinery.rs",
			"crates/swarm/src/refinery/batch.rs",
			"crates/swarm/src/refinery_guards.rs",
			"crates/swarm/src/refinery_guards/host.rs",
			"crates/swarm/src/host_patch.rs",
			"crates/swarm/src/tool_exposure.rs",
			"crates/toolpack/src/profiles.rs",
			"crates/toolpack/src/root_set.rs",
			"crates/toolpack/src/tool_pack.rs",
			"crates/toolpack/src/tool_pack/general.rs",
			"crates/swarm/src/prompts.rs",
			"crates/agent/src/verification.rs",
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

	/// The list names the apparatus as it is. An entry whose path is not in the tree protects
	/// nothing, which is how the list went quiet when the crate split moved the apparatus under
	/// `crates/`: the old test checked the predicate against strings, and strings match whether
	/// or not the file is there. This test runs in this repository, so every entry has to exist
	/// relative to the workspace root.
	#[test]
	fn every_protected_path_names_something_in_the_tree() {
		// `CARGO_MANIFEST_DIR` is `<workspace root>/crates/tools`, so the root is two above it.
		let root = Path::new(env!("CARGO_MANIFEST_DIR"))
			.parent()
			.and_then(Path::parent)
			.expect("the workspace root above crates/tools");
		for path in PROTECTED_FILES {
			assert!(
				root.join(path).is_file(),
				"{path} is on the protected list but is not a file in this tree"
			);
		}
		for dir in PROTECTED_DIRS {
			assert!(
				root.join(dir).is_dir(),
				"{dir}/ is on the protected list but is not a directory in this tree"
			);
		}
	}

	#[test]
	fn a_spelling_that_only_reaches_git_through_a_backslash_is_seen() {
		assert!(reaches_git_dir_as_spelled(".git\\config"));
		assert!(reaches_git_dir_as_spelled(".git\\hooks\\pre-commit"));
		assert!(reaches_git_dir_as_spelled("sub\\.git\\config"));
		assert!(reaches_git_dir_as_spelled("x\\..\\.git\\config"));
		assert!(!reaches_git_dir_as_spelled(".gitignore"));
		assert!(!reaches_git_dir_as_spelled("github\\workflows\\ci.yml"));
		assert!(!reaches_git_dir_as_spelled("src\\main.rs"));
		// The name is read without regard to case: a filesystem that does the same would take
		// `.GIT` for `.git`.
		assert!(reaches_git_dir_as_spelled(".GIT/config"));
		assert!(reaches_git_dir_as_spelled("sub\\.Git\\config"));
		assert!(!reaches_git_dir_as_spelled(".gitignore"));
	}

	#[test]
	fn the_git_directory_behind_a_workspace_is_found_and_refused() {
		let nanos = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.expect("clock")
			.as_nanos();
		let root = std::env::temp_dir()
			.join(format!("loop-protected-git-{}-{nanos}", std::process::id()));
		let _ = std::fs::remove_dir_all(&root);
		std::fs::create_dir_all(root.join(".git/hooks")).expect("seed .git");
		std::fs::create_dir_all(root.join("sub/.git")).expect("seed a nested .git");
		let canonical = root.canonicalize_plain().expect("canonical temp root");

		// The root's own git directory, and a nested repository's, are in.
		assert!(in_git_dir(&canonical, &canonical.join(".git")));
		assert!(in_git_dir(
			&canonical,
			&canonical.join(".git/hooks/pre-commit")
		));
		assert!(in_git_dir(
			&canonical,
			&canonical.join(".git/loop/permissions.json")
		));
		assert!(in_git_dir(&canonical, &canonical.join("sub/.git/config")));
		// Read without regard to case, so a filesystem that does the same is no way around.
		assert!(in_git_dir(
			&canonical,
			&canonical.join(".GIT/hooks/pre-commit")
		));

		// Ordinary names are not: a dotfile, a same-looking directory, the root itself.
		assert!(!in_git_dir(&canonical, &canonical.join(".gitignore")));
		assert!(!in_git_dir(&canonical, &canonical.join("github/ci.yml")));
		assert!(!in_git_dir(&canonical, &canonical.join("src/main.rs")));
		assert!(!in_git_dir(&canonical, &canonical));

		// A pointer file naming a directory inside the workspace protects that directory too;
		// one naming a directory outside it is already refused as outside the workspace.
		let wt = std::env::temp_dir()
			.join(format!("loop-protected-wt-{}-{nanos}", std::process::id()));
		let _ = std::fs::remove_dir_all(&wt);
		std::fs::create_dir_all(wt.join("gitstore/worktrees/wt"))
			.expect("seed the real git dir");
		std::fs::write(wt.join(".git"), "gitdir: gitstore/worktrees/wt\n")
			.expect("seed the pointer file");
		let canonical_wt = wt.canonicalize_plain().expect("canonical worktree");
		assert!(git_dir_behind(&canonical_wt).is_some_and(|real| real.ends_with("wt")));
		assert!(in_git_dir(
			&canonical_wt,
			&canonical_wt.join("gitstore/worktrees/wt/HEAD")
		));
		assert!(!in_git_dir(
			&canonical_wt,
			&canonical_wt.join("gitstore/other")
		));
		assert!(in_git_dir(&canonical_wt, &canonical_wt.join(".git")));
		let _ = std::fs::remove_dir_all(&canonical);
		let _ = std::fs::remove_dir_all(&canonical_wt);
	}
}
