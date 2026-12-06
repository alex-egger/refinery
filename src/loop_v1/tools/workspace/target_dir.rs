//! Effective Cargo target directory resolution and the per-target async build lock registry.

#[cfg(test)]
use std::sync::atomic::Ordering;
use std::{
	collections::HashMap,
	env, fs,
	path::{Component, Path, PathBuf},
	sync::{Arc, LazyLock, Mutex},
};

use crate::loop_v1::paths::CanonicalizeExt;

#[cfg(test)]
use super::io::ATOMIC_TMP_COUNTER;
use super::{WORKSPACE_ROOT, is_isolated_worktree, workspace_root};

const MAX_CACHED_TARGET_LOCKS: usize = 256;
/// Keyed async lock registry serializing Cargo invocations per canonical effective target
/// directory so independent target directories build concurrently while shared target
/// directories (including worktrees sharing `LOOP_SWARM_TARGET_DIR` or host `target/`)
/// never thrash `.cargo-lock` or interleave pre-flight checks.
static CARGO_TARGET_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> =
	LazyLock::new(|| Mutex::new(HashMap::new()));

/// Canonicalize a target directory path even when trailing segments do not yet exist on disk,
/// ensuring pre-creation and post-creation lookups resolve to the exact same lock key.
pub(crate) fn canonicalize_target_dir_key(path: &Path) -> PathBuf {
	let abs = if path.is_absolute() {
		path.to_path_buf()
	} else {
		workspace_root().join(path)
	};
	let mut lexical = PathBuf::new();
	for comp in abs.components() {
		match comp {
			Component::Prefix(p) => lexical.push(p.as_os_str()),
			Component::RootDir => lexical.push(comp.as_os_str()),
			Component::CurDir => {}
			Component::ParentDir => {
				let _ = lexical.pop();
			}
			Component::Normal(seg) => lexical.push(seg),
		}
	}

	let mut tail = Vec::new();
	let mut cursor = lexical.as_path();
	while !cursor.exists() {
		if let Some(name) = cursor.file_name() {
			tail.push(name.to_os_string());
		}
		match cursor.parent() {
			Some(parent) if !parent.as_os_str().is_empty() => cursor = parent,
			_ => break,
		}
	}

	let mut resolved = cursor
		.canonicalize_plain()
		.unwrap_or_else(|_| cursor.to_path_buf());
	for seg in tail.into_iter().rev() {
		resolved.push(seg);
	}
	resolved
}

fn cargo_config_target_dir(start_root: &Path) -> Option<PathBuf> {
	for ancestor in start_root.ancestors() {
		let dot_cargo = ancestor.join(".cargo");
		for candidate in [dot_cargo.join("config.toml"), dot_cargo.join("config")] {
			let Ok(raw) = fs::read_to_string(&candidate) else {
				continue;
			};
			let Ok(table) = toml::from_str::<toml::Table>(&raw) else {
				continue;
			};
			if let Some(target_dir) = table
				.get("build")
				.and_then(toml::Value::as_table)
				.and_then(|b| b.get("target-dir"))
				.and_then(toml::Value::as_str)
				.map(str::trim)
				.filter(|s| !s.is_empty())
			{
				let p = Path::new(target_dir);
				return Some(if p.is_absolute() {
					p.to_path_buf()
				} else {
					ancestor.join(p)
				});
			}
		}
	}
	None
}

fn default_workspace_target_dir(root: &Path) -> PathBuf {
	let mut workspace_manifest_dir = None;
	let mut cargo_lock_dir = None;
	for ancestor in root.ancestors() {
		if cargo_lock_dir.is_none() && ancestor.join("Cargo.lock").is_file() {
			cargo_lock_dir = Some(ancestor.to_path_buf());
		}
		let manifest = ancestor.join("Cargo.toml");
		if manifest.is_file()
			&& let Ok(raw) = fs::read_to_string(&manifest)
			&& let Ok(table) = toml::from_str::<toml::Table>(&raw)
			&& table.contains_key("workspace")
		{
			workspace_manifest_dir = Some(ancestor.to_path_buf());
		}
	}
	workspace_manifest_dir
		.or(cargo_lock_dir)
		.unwrap_or_else(|| root.to_path_buf())
		.join("target")
}

pub(crate) fn shared_host_target_dir_with_env(swarm_target_env: Option<&str>) -> PathBuf {
	if let Some(trimmed) = swarm_target_env.map(str::trim).filter(|s| !s.is_empty()) {
		let raw = Path::new(trimmed);
		let resolved = if raw.is_absolute() {
			raw.to_path_buf()
		} else {
			WORKSPACE_ROOT.join(raw)
		};
		return canonicalize_target_dir_key(&resolved);
	}
	canonicalize_target_dir_key(&default_workspace_target_dir(&WORKSPACE_ROOT))
}

pub(crate) fn shared_host_target_dir() -> PathBuf {
	let swarm_env = env::var("LOOP_SWARM_TARGET_DIR").ok();
	shared_host_target_dir_with_env(swarm_target_env_ref(&swarm_env))
}

#[inline]
fn swarm_target_env_ref(opt: &Option<String>) -> Option<&str> {
	opt.as_deref()
}

pub(crate) fn resolve_effective_cargo_target_dir_with_env(
	active_root: &Path,
	is_isolated: bool,
	cargo_target_env: Option<&str>,
	swarm_target_env: Option<&str>,
) -> PathBuf {
	if let Some(trimmed) = cargo_target_env.map(str::trim).filter(|s| !s.is_empty()) {
		let raw = Path::new(trimmed);
		let resolved = if raw.is_absolute() {
			raw.to_path_buf()
		} else {
			active_root.join(raw)
		};
		return canonicalize_target_dir_key(&resolved);
	}
	if is_isolated {
		return shared_host_target_dir_with_env(swarm_target_env);
	}
	if let Some(configured) = cargo_config_target_dir(active_root) {
		return canonicalize_target_dir_key(&configured);
	}
	canonicalize_target_dir_key(&default_workspace_target_dir(active_root))
}

/// Resolve the canonical effective Cargo target directory for the active task context.
pub(crate) fn effective_cargo_target_dir() -> PathBuf {
	let active_root = workspace_root();
	let is_isolated = is_isolated_worktree();
	let cargo_env = env::var("CARGO_TARGET_DIR").ok();
	let swarm_env = env::var("LOOP_SWARM_TARGET_DIR").ok();
	resolve_effective_cargo_target_dir_with_env(
		&active_root,
		is_isolated,
		cargo_env.as_deref(),
		swarm_env.as_deref(),
	)
}

/// Acquire the shared async Cargo lock handle for `target_dir`.
pub(crate) fn cargo_lock_for_target_dir(target_dir: &Path) -> Arc<tokio::sync::Mutex<()>> {
	let key = canonicalize_target_dir_key(target_dir);
	let mut guard = CARGO_TARGET_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
	if let Some(existing) = guard.get(&key) {
		return Arc::clone(existing);
	}
	if guard.len() >= MAX_CACHED_TARGET_LOCKS {
		guard.retain(|_, lock| Arc::strong_count(lock) > 1);
	}
	let created = Arc::new(tokio::sync::Mutex::new(()));
	guard.insert(key, Arc::clone(&created));
	created
}

/// Acquire the async Cargo lock handle for the calling task's effective target directory.
pub(crate) fn active_cargo_lock() -> Arc<tokio::sync::Mutex<()>> {
	cargo_lock_for_target_dir(&effective_cargo_target_dir())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn per_target_cargo_lock_registry_shares_same_target_and_separates_distinct_targets() {
		let base = env::temp_dir().join(format!(
			"loop_cargo_lock_test_{}_{}",
			std::process::id(),
			ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
		));
		let ws_a = base.join("ws_a");
		let ws_b = base.join("ws_b");
		fs::create_dir_all(&ws_a).unwrap();
		fs::create_dir_all(&ws_b).unwrap();

		let target_a_pre = ws_a.join("target");
		let lock_a1 = cargo_lock_for_target_dir(&target_a_pre);
		let lock_a2 = cargo_lock_for_target_dir(&ws_a.join("./sub/../target"));
		assert!(
			Arc::ptr_eq(&lock_a1, &lock_a2),
			"lexically equivalent target paths must share the same Mutex"
		);

		// Creating the target directory afterwards must still map to the exact same key.
		fs::create_dir_all(&target_a_pre).unwrap();
		let lock_a3 = cargo_lock_for_target_dir(&target_a_pre);
		assert!(
			Arc::ptr_eq(&lock_a1, &lock_a3),
			"pre-creation and post-creation target dir must return identical Mutex"
		);

		let lock_b = cargo_lock_for_target_dir(&ws_b.join("target"));
		assert!(
			!Arc::ptr_eq(&lock_a1, &lock_b),
			"distinct target directories must get independent Mutex instances"
		);

		// Effective target dir honors shared swarm target dir across isolated worktrees.
		let shared = base.join("shared-target");
		let shared_str = shared.to_str().unwrap();
		let eff_iso_a =
			resolve_effective_cargo_target_dir_with_env(&ws_a, true, None, Some(shared_str));
		let eff_iso_b =
			resolve_effective_cargo_target_dir_with_env(&ws_b, true, None, Some(shared_str));
		assert_eq!(eff_iso_a, eff_iso_b);
		assert!(Arc::ptr_eq(
			&cargo_lock_for_target_dir(&eff_iso_a),
			&cargo_lock_for_target_dir(&eff_iso_b)
		));

		let _ = fs::remove_dir_all(&base);
	}
}
