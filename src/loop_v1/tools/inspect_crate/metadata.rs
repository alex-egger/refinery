//! `cargo metadata` index caching, crate resolution, and sandboxed crate source walking.

use core::result::Result;
use std::{
	collections::{BTreeMap, HashMap, HashSet},
	ffi::OsString,
	fs,
	path::{Component, Path, PathBuf},
	process::Command,
	sync::{Arc, LazyLock, Mutex, MutexGuard},
};

use rig::tool::ToolExecutionError;
use serde::Deserialize;

use crate::loop_v1::paths::CanonicalizeExt;
use crate::loop_v1::tools::workspace::workspace_root;

const MAX_CRATE_FILES_SCAN: usize = 800;
const MAX_STDERR_CHARS: usize = 1200;
const CARGO_ENV: &str = "CARGO";

#[derive(Debug, Clone)]
pub(super) struct CrateEntry {
	pub name: String,
	pub lib_name: Option<String>,
	pub version: String,
	pub root_dir: PathBuf,
	pub entry_src: PathBuf,
	pub is_workspace_member: bool,
}

#[derive(Debug)]
pub(super) struct CargoMetaIndex {
	pub crates: Vec<CrateEntry>,
}

#[derive(Deserialize)]
struct RawCargoMetadata {
	packages: Vec<RawPackage>,
	#[serde(default)]
	workspace_members: Vec<String>,
}

#[derive(Deserialize)]
struct RawPackage {
	id: String,
	name: String,
	version: String,
	manifest_path: String,
	#[serde(default)]
	targets: Vec<RawTarget>,
}

#[derive(Deserialize)]
struct RawTarget {
	name: String,
	#[serde(default)]
	kind: Vec<String>,
	src_path: String,
}

/// Process-wide index cache keyed by canonical active workspace root. A guard is
/// always dropped before Cargo is spawned.
static CARGO_META_CACHE: LazyLock<Mutex<HashMap<PathBuf, Arc<CargoMetaIndex>>>> =
	LazyLock::new(|| Mutex::new(HashMap::new()));

fn cache_lock() -> MutexGuard<'static, HashMap<PathBuf, Arc<CargoMetaIndex>>> {
	CARGO_META_CACHE
		.lock()
		.unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Loads the metadata index for the canonical active workspace root.
/// Failures are not cached: a corrected manifest/lockfile can be retried, and
/// every attempt is still `--offline --locked`, with the resolve graph filtered
/// to the host platform.
pub(super) fn load_cargo_meta() -> Result<Arc<CargoMetaIndex>, ToolExecutionError> {
	let key = workspace_cache_key(&workspace_root());
	{
		let cache = cache_lock();
		if let Some(hit) = cache.get(&key) {
			return Ok(Arc::clone(hit));
		}
	}

	let fresh = Arc::new(run_cargo_metadata(&key).map_err(ToolExecutionError::other)?);
	// Re-check under the lock so concurrent callers for the same root share one
	// handle rather than replacing each other's index.
	Ok(Arc::clone(cache_lock().entry(key).or_insert(fresh)))
}

/// Stable cache key for a workspace root, without changing process cwd.
fn workspace_cache_key(root: &Path) -> PathBuf {
	if let Ok(canon) = root.canonicalize_plain() {
		return canon;
	}
	// A missing root still gets a lexical key (`a/b/..` normalises to `a`).
	let mut key = PathBuf::new();
	for component in root.components() {
		match component {
			Component::CurDir => {}
			Component::ParentDir => {
				key.pop();
			}
			other => key.push(other.as_os_str()),
		}
	}
	key
}

fn cargo_executable_from(configured: Option<OsString>) -> OsString {
	configured
		.filter(|value| !value.is_empty())
		.unwrap_or_else(|| OsString::from("cargo"))
}

fn configured_cargo() -> OsString {
	cargo_executable_from(std::env::var_os(CARGO_ENV))
}

/// The host target triple (`x86_64-unknown-linux-gnu`), assembled from `cfg` values
/// so no `rustc` subprocess is needed. `None` on a host outside the supported set,
/// in which case the metadata call simply goes unfiltered.
fn host_target_triple() -> Option<String> {
	let arch = if cfg!(target_arch = "x86_64") {
		"x86_64"
	} else if cfg!(target_arch = "aarch64") {
		"aarch64"
	} else if cfg!(target_arch = "x86") {
		"x86"
	} else if cfg!(target_arch = "riscv64") {
		"riscv64"
	} else {
		return None;
	};
	let (vendor, os) = if cfg!(target_os = "linux") {
		("unknown", "linux")
	} else if cfg!(target_os = "macos") {
		("apple", "darwin")
	} else if cfg!(target_os = "windows") {
		("pc", "windows")
	} else if cfg!(target_os = "freebsd") {
		("unknown", "freebsd")
	} else {
		return None;
	};
	let env = if cfg!(target_env = "gnu") {
		"gnu"
	} else if cfg!(target_env = "musl") {
		"musl"
	} else if cfg!(target_env = "msvc") {
		"msvc"
	} else {
		""
	};
	Some(if env.is_empty() {
		format!("{arch}-{vendor}-{os}")
	} else {
		format!("{arch}-{vendor}-{os}-{env}")
	})
}

fn cargo_metadata_command(root: &Path) -> Command {
	let mut cmd = Command::new(configured_cargo());
	cmd.args(["metadata", "--format-version", "1", "--offline", "--locked"]);
	// `cargo metadata --offline` needs the source of every package in the resolve
	// graph, including crates that are only built for other platforms and that a
	// host-only build never downloads. Restricting the graph to the host keeps
	// `--offline` workable on a clean machine: the host build fetched exactly these.
	if let Some(triple) = host_target_triple() {
		cmd.arg("--filter-platform").arg(triple);
	}
	cmd.arg("--manifest-path")
		.arg(root.join("Cargo.toml"))
		.current_dir(root);
	cmd
}

fn bounded_stderr(stderr: &[u8]) -> String {
	let raw = String::from_utf8_lossy(stderr);
	let trimmed = raw.trim();
	let total = trimmed.chars().count();
	if total <= MAX_STDERR_CHARS {
		return trimmed.to_string();
	}
	let tail: String = trimmed.chars().skip(total - MAX_STDERR_CHARS).collect();
	format!("... [last {MAX_STDERR_CHARS} chars of stderr]\n{tail}")
}

fn run_cargo_metadata(root: &Path) -> Result<CargoMetaIndex, String> {
	let manifest = root.join("Cargo.toml");
	let output = cargo_metadata_command(root).output().map_err(|e| {
		format!(
			"cannot run `cargo metadata` for workspace {} (manifest {}): {e}; check the configured {CARGO_ENV} executable",
			root.display(),
			manifest.display()
		)
	})?;
	if !output.status.success() {
		return Err(format!(
			"`cargo metadata` failed for workspace {} (manifest {}) with --offline --locked ({}); make Cargo.toml/Cargo.lock consistent and cache dependencies offline. stderr: {}",
			root.display(),
			manifest.display(),
			output.status,
			bounded_stderr(&output.stderr)
		));
	}
	parse_cargo_metadata(&output.stdout).map_err(|e| {
		format!(
			"invalid `cargo metadata` JSON for workspace {} (manifest {}): {e}",
			root.display(),
			manifest.display()
		)
	})
}

fn parse_cargo_metadata(stdout: &[u8]) -> Result<CargoMetaIndex, String> {
	let raw: RawCargoMetadata = serde_json::from_slice(stdout).map_err(|e| e.to_string())?;
	let ws_members: HashSet<&str> = raw.workspace_members.iter().map(String::as_str).collect();
	let mut dedup: BTreeMap<(String, String), CrateEntry> = BTreeMap::new();
	for pkg in raw.packages {
		let manifest = PathBuf::from(&pkg.manifest_path);
		let Some(parent) = manifest.parent() else {
			continue;
		};
		let Ok(root_dir) = parent.canonicalize_plain() else {
			continue;
		};

		let lib_target = pkg
			.targets
			.iter()
			.find(|t| {
				t.kind
					.iter()
					.any(|k| k == "lib" || k == "rlib" || k == "proc-macro")
			})
			.or_else(|| pkg.targets.first());

		let lib_name = lib_target.map(|t| t.name.clone());
		let entry_src = lib_target
			.and_then(|t| PathBuf::from(&t.src_path).canonicalize_plain().ok())
			.unwrap_or_else(|| root_dir.join("src/lib.rs"));

		let is_workspace_member = ws_members.contains(pkg.id.as_str());
		let key = (pkg.name.clone(), pkg.version.clone());
		if dedup
			.get(&key)
			.is_some_and(|old| old.is_workspace_member && !is_workspace_member)
		{
			continue;
		}
		dedup.insert(
			key,
			CrateEntry {
				name: pkg.name,
				lib_name,
				version: pkg.version,
				root_dir,
				entry_src,
				is_workspace_member,
			},
		);
	}

	Ok(CargoMetaIndex {
		crates: dedup.into_values().collect(),
	})
}

pub(super) fn norm_crate_key(s: &str) -> String {
	s.trim().to_ascii_lowercase().replace('-', "_")
}

pub(super) fn resolve_crate<'a>(
	index: &'a CargoMetaIndex,
	query: &str,
) -> Result<&'a CrateEntry, ToolExecutionError> {
	let q = norm_crate_key(query);
	if q.is_empty() {
		return Err(ToolExecutionError::other("`crate_name` cannot be empty"));
	}

	// Exact matches: workspace members outrank dependency versions. Ties are
	// broken by version then root path so the chosen entry never depends on the
	// order Cargo happened to emit packages in.
	if let Some(found) = index
		.crates
		.iter()
		.filter(|c| {
			norm_crate_key(&c.name) == q
				|| c.lib_name
					.as_deref()
					.is_some_and(|ln| norm_crate_key(ln) == q)
		})
		.min_by_key(|c| {
			(
				u8::from(!c.is_workspace_member),
				c.version.as_str(),
				c.root_dir.as_path(),
			)
		}) {
		return Ok(found);
	}

	let candidates: Vec<&CrateEntry> = index
		.crates
		.iter()
		.filter(|c| {
			norm_crate_key(&c.name).contains(&q)
				|| c.lib_name
					.as_deref()
					.is_some_and(|ln| norm_crate_key(ln).contains(&q))
		})
		.collect();

	if candidates.len() == 1 {
		return Ok(candidates[0]);
	}

	let hint = if !candidates.is_empty() {
		let names: Vec<String> = candidates
			.iter()
			.take(12)
			.map(|c| format!("{} ({})", c.name, c.version))
			.collect();
		format!("did you mean: {}", names.join(", "))
	} else {
		"omit `crate_name` to list all resolved crates".to_string()
	};

	Err(ToolExecutionError::other(format!(
		"crate '{query}' not found in Cargo metadata ({hint})"
	)))
}

pub(super) fn format_crate_list(index: &CargoMetaIndex) -> String {
	let mut lines = Vec::with_capacity(index.crates.len() + 1);
	lines.push(format!("cargo crates ({} resolved):", index.crates.len()));
	for c in &index.crates {
		let alias = match c.lib_name.as_deref() {
			Some(ln) if norm_crate_key(ln) != norm_crate_key(&c.name) => {
				format!(" [lib: {ln}]")
			}
			_ => String::new(),
		};
		let tag = if c.is_workspace_member {
			" (workspace)"
		} else {
			""
		};
		lines.push(format!("  {} v{}{alias}{tag}", c.name, c.version));
	}
	lines.join("\n")
}

pub(super) fn resolve_crate_subpath(
	entry: &CrateEntry,
	rel: &str,
) -> Result<PathBuf, ToolExecutionError> {
	let candidate = entry.root_dir.join(rel);
	let canon = candidate.canonicalize_plain().map_err(|_| {
		ToolExecutionError::other(format!(
			"path '{rel}' not found inside crate {} v{}",
			entry.name, entry.version
		))
	})?;
	if !canon.starts_with(&entry.root_dir) {
		return Err(ToolExecutionError::other(format!(
			"path '{rel}' escapes crate root"
		)));
	}
	Ok(canon)
}

pub(super) fn rel_to_crate(entry: &CrateEntry, path: &Path) -> String {
	path.strip_prefix(&entry.root_dir)
		.unwrap_or(path)
		.to_string_lossy()
		.replace('\\', "/")
}

pub(super) fn collect_crate_rs_files(
	entry: &CrateEntry,
	scope: Option<&str>,
) -> Result<Vec<PathBuf>, ToolExecutionError> {
	let start = match scope.map(str::trim).filter(|s| !s.is_empty()) {
		Some(rel) => resolve_crate_subpath(entry, rel)?,
		None => {
			let src_dir = entry.root_dir.join("src");
			if src_dir.is_dir() {
				src_dir
			} else {
				entry.root_dir.clone()
			}
		}
	};

	let mut files = Vec::new();
	if start.is_file() {
		files.push(start);
		return Ok(files);
	}
	let mut visited = HashSet::new();
	walk_rs_files(&start, &entry.root_dir, &mut visited, &mut files);
	Ok(files)
}

fn walk_rs_files(
	dir: &Path,
	root_bound: &Path,
	visited: &mut HashSet<PathBuf>,
	out: &mut Vec<PathBuf>,
) {
	if out.len() >= MAX_CRATE_FILES_SCAN {
		return;
	}
	if let Ok(canon_dir) = dir.canonicalize_plain()
		&& !visited.insert(canon_dir)
	{
		return;
	}
	let Ok(rd) = fs::read_dir(dir) else {
		return;
	};
	let mut entries: Vec<_> = rd.filter_map(Result::ok).collect();
	entries.sort_by_key(|e| e.file_name());

	for ent in entries {
		if out.len() >= MAX_CRATE_FILES_SCAN {
			return;
		}
		let name = ent.file_name();
		let name_str = name.to_string_lossy();
		if matches!(
			name_str.as_ref(),
			"target" | ".git" | "tests" | "examples" | "benches" | "tests.rs" | "test.rs"
		) || name_str.ends_with("_tests.rs")
			|| name_str.ends_with("_test.rs")
		{
			continue;
		}
		let path = ent.path();
		let Ok(canon) = path.canonicalize_plain() else {
			continue;
		};
		if !canon.starts_with(root_bound) {
			continue;
		}
		if canon.is_dir() {
			walk_rs_files(&canon, root_bound, visited, out);
		} else if canon.extension().and_then(|s| s.to_str()) == Some("rs") {
			out.push(canon);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;
	use std::{
		ffi::OsStr,
		sync::atomic::{AtomicUsize, Ordering},
	};

	static TEST_DIR_SEQ: AtomicUsize = AtomicUsize::new(1);

	fn test_dir() -> PathBuf {
		let dir = std::env::temp_dir().join(format!(
			"inspect-crate-metadata-{}-{}",
			std::process::id(),
			TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed)
		));
		let _ = fs::remove_dir_all(&dir);
		fs::create_dir_all(&dir).unwrap();
		dir
	}

	fn synthetic_entry(name: &str, version: &str, member: bool) -> CrateEntry {
		let root = PathBuf::from("/synthetic").join(format!("{name}-{version}"));
		CrateEntry {
			name: name.to_string(),
			lib_name: None,
			version: version.to_string(),
			root_dir: root.clone(),
			entry_src: root.join("src/lib.rs"),
			is_workspace_member: member,
		}
	}

	#[test]
	fn exact_resolution_prefers_workspace_member_over_dependency_versions() {
		let mut member = synthetic_entry("shared-name", "0.1.0", true);
		member.lib_name = Some("shared_alias".to_string());
		let new_dep = synthetic_entry("shared-name", "9.0.0", false);
		let index = CargoMetaIndex {
			crates: vec![new_dep, member.clone()],
		};

		let by_name = resolve_crate(&index, "shared-name").unwrap();
		assert!(by_name.is_workspace_member);
		assert_eq!(by_name.version, "0.1.0");
		let by_alias = resolve_crate(&index, "SHARED_ALIAS").unwrap();
		assert!(by_alias.is_workspace_member);
		assert_eq!(by_alias.root_dir, member.root_dir);
	}

	#[test]
	fn exact_resolution_is_deterministic_when_names_collide() {
		let older = synthetic_entry("dup", "1.0.0", false);
		let newer = synthetic_entry("dup", "2.0.0", false);
		let forward = CargoMetaIndex {
			crates: vec![older.clone(), newer.clone()],
		};
		let reverse = CargoMetaIndex {
			crates: vec![newer, older],
		};

		let a = resolve_crate(&forward, "dup").unwrap();
		let b = resolve_crate(&reverse, "dup").unwrap();
		assert_eq!(a.version, "1.0.0");
		assert_eq!(
			(a.version.as_str(), &a.root_dir),
			(b.version.as_str(), &b.root_dir)
		);
	}

	#[test]
	fn cache_key_normalises_workspace_root_without_touching_cwd() {
		let root = test_dir();
		let nested = root.join("nested");
		fs::create_dir_all(&nested).unwrap();
		let cwd = std::env::current_dir().unwrap();

		let key = workspace_cache_key(&root);
		assert_eq!(key, root.canonicalize_plain().unwrap());
		assert_eq!(workspace_cache_key(&nested.join("..")), key);
		assert_eq!(workspace_cache_key(&root.join("missing").join("..")), key);
		let other = test_dir();
		assert_ne!(workspace_cache_key(&other), key);
		assert_eq!(std::env::current_dir().unwrap(), cwd);

		let _ = fs::remove_dir_all(&other);
		let _ = fs::remove_dir_all(&root);
	}

	#[test]
	fn cargo_executable_falls_back_only_when_unconfigured() {
		assert_eq!(
			cargo_executable_from(Some(OsString::from("/tools/cargo"))),
			OsString::from("/tools/cargo")
		);
		assert_eq!(
			cargo_executable_from(Some(OsString::new())),
			OsString::from("cargo")
		);
		assert_eq!(cargo_executable_from(None), OsString::from("cargo"));
	}

	#[test]
	fn metadata_command_is_root_scoped_offline_locked_and_host_filtered() {
		let root = Path::new("/synthetic/workspace");
		let cmd = cargo_metadata_command(root);

		assert_eq!(cmd.get_program(), configured_cargo().as_os_str());
		assert_eq!(cmd.get_current_dir(), Some(root));
		let mut expected = vec![
			OsStr::new("metadata"),
			OsStr::new("--format-version"),
			OsStr::new("1"),
			OsStr::new("--offline"),
			OsStr::new("--locked"),
		];
		// Without the host filter, `--offline` demands the sources of crates that are
		// only built for other platforms and that a host-only build never downloads.
		let triple = host_target_triple().expect("test runs on a supported host");
		expected.extend([OsStr::new("--filter-platform"), OsStr::new(&triple)]);
		let manifest = root.join("Cargo.toml");
		expected.extend([OsStr::new("--manifest-path"), manifest.as_os_str()]);
		let args: Vec<_> = cmd.get_args().collect();
		assert_eq!(args, expected);
	}

	#[test]
	fn host_target_triple_is_well_formed() {
		let triple = host_target_triple().expect("test runs on a supported host");
		let parts: Vec<&str> = triple.split('-').collect();
		assert!(
			(3..=4).contains(&parts.len()) && parts.iter().all(|part| !part.is_empty()),
			"malformed triple {triple}"
		);
		assert_eq!(triple, triple.to_ascii_lowercase(), "triples are lowercase");
	}

	#[test]
	fn metadata_error_stderr_is_bounded_and_keeps_tail() {
		let long = "x".repeat(MAX_STDERR_CHARS * 3);
		let bounded = bounded_stderr(format!("noise\n{long}\nlast error").as_bytes());
		assert!(bounded.starts_with("... [last"), "{bounded}");
		assert!(bounded.ends_with("last error"), "{bounded}");
		assert!(bounded.chars().count() < MAX_STDERR_CHARS * 2);
		assert_eq!(bounded_stderr(b"  short error\n"), "short error");
	}

	#[test]
	fn parsing_prefers_workspace_member_for_colliding_packages() {
		let root = test_dir();
		let member_dir = root.join("member");
		let dep_dir = root.join("dep");
		for dir in [&member_dir, &dep_dir] {
			fs::create_dir_all(dir.join("src")).unwrap();
			fs::write(dir.join("src/lib.rs"), "").unwrap();
		}
		let package = |dir: &Path, id: &str| {
			json!({
				"id": id,
				"name": "dup",
				"version": "1.0.0",
				"manifest_path": dir.join("Cargo.toml"),
				"targets": [{
					"name": "dup",
					"kind": ["lib"],
					"src_path": dir.join("src/lib.rs"),
				}],
			})
		};
		let raw = json!({
			"packages": [package(&dep_dir, "dep 1.0.0"), package(&member_dir, "member 1.0.0")],
			"workspace_members": ["member 1.0.0"],
		});
		let bytes = serde_json::to_vec(&raw).unwrap();

		let index = parse_cargo_metadata(&bytes).unwrap();
		assert_eq!(index.crates.len(), 1);
		assert!(index.crates[0].is_workspace_member);
		assert_eq!(
			index.crates[0].root_dir,
			member_dir.canonicalize_plain().unwrap()
		);
		assert!(parse_cargo_metadata(b"not json").is_err());

		let _ = fs::remove_dir_all(&root);
	}
}
