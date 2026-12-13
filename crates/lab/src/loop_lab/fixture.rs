//! Immutable fixture copying, deterministic Git identity, and independent change evidence.

use std::{
	collections::{BTreeMap, BTreeSet},
	fs,
	path::{Component, Path, PathBuf},
	time::Duration,
};

use refinery_base::paths::CanonicalizeExt;
use refinery_tools::{
	diff::generate_file_diff,
	workspace::{fnv1a64, is_secret_path},
};

use super::process::{MAX_LOG_BYTES, ProcessRequest, args, run_process};

const MAX_TEMPLATE_FILES: usize = 512;
const MAX_TEMPLATE_TOTAL_BYTES: u64 = 4 * 1024 * 1024;
const MAX_PATCH_SOURCE_BYTES: u64 = 1024 * 1024;
const MAX_PATCH_BYTES: usize = 512 * 1024;
const FIXED_COMMIT_DATE: &str = "2000-01-01T00:00:00Z";

#[derive(Debug, Clone, PartialEq, Eq)]
enum FileKind {
	Regular,
	Symlink,
	Other,
}

#[derive(Debug, Clone)]
struct FileState {
	kind: FileKind,
	len: u64,
	digest: String,
	bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Snapshot {
	files: BTreeMap<String, FileState>,
	pub complete: bool,
	pub errors: Vec<String>,
}

#[derive(Debug)]
pub(crate) struct PreparedFixture {
	pub digest: String,
	pub base_commit: String,
	pub snapshot: Snapshot,
}

#[derive(Debug)]
pub(crate) struct FixtureObservation {
	pub changed_files: Vec<String>,
	pub off_scope_files: Vec<String>,
	pub scope_checked: bool,
	pub scope_passed: bool,
	pub head_commit: Option<String>,
	pub diff_stat: Option<String>,
	pub patch: String,
	pub unsafe_changes: Vec<String>,
	pub snapshot_errors: Vec<String>,
	pub patch_truncated: bool,
}

fn normalize_relative(raw: &str) -> Result<PathBuf, String> {
	let path = Path::new(raw);
	if raw.trim().is_empty() || path.is_absolute() {
		return Err(format!(
			"path must be a nonempty workspace-relative path: `{raw}`"
		));
	}
	let mut normalized = PathBuf::new();
	for component in path.components() {
		match component {
			Component::Normal(part) if part != ".git" && part != "target" => {
				normalized.push(part);
			}
			_ => return Err(format!("unsafe or reserved path `{raw}`")),
		}
	}
	if normalized.as_os_str().is_empty() {
		return Err("path resolved to the fixture root".to_string());
	}
	Ok(normalized)
}

fn should_skip(root: &Path, path: &Path) -> bool {
	path.strip_prefix(root)
		.ok()
		.and_then(|relative| relative.components().next())
		.is_some_and(|component| {
			matches!(component, Component::Normal(part) if part == ".git" || part == "target")
		})
}

fn visit_snapshot(root: &Path, current: &Path, snapshot: &mut Snapshot) {
	let entries = match fs::read_dir(current) {
		Ok(entries) => entries,
		Err(error) => {
			snapshot.complete = false;
			snapshot
				.errors
				.push(format!("read_dir {}: {error}", current.display()));
			return;
		}
	};
	for entry in entries {
		let entry = match entry {
			Ok(entry) => entry,
			Err(error) => {
				snapshot.complete = false;
				snapshot.errors.push(error.to_string());
				continue;
			}
		};
		let path = entry.path();
		if should_skip(root, &path) {
			continue;
		}
		let metadata = match fs::symlink_metadata(&path) {
			Ok(metadata) => metadata,
			Err(error) => {
				snapshot.complete = false;
				snapshot
					.errors
					.push(format!("metadata {}: {error}", path.display()));
				continue;
			}
		};
		if metadata.is_dir() {
			if metadata.file_type().is_symlink() {
				snapshot.complete = false;
				snapshot
					.errors
					.push(format!("symlink directory {}", path.display()));
				continue;
			}
			visit_snapshot(root, &path, snapshot);
			continue;
		}
		let relative = match path.strip_prefix(root) {
			Ok(relative) => match relative.to_str() {
				Some(relative) => relative.replace('\\', "/"),
				None => {
					snapshot.complete = false;
					snapshot
						.errors
						.push("fixture path is not UTF-8".to_string());
					continue;
				}
			},
			Err(_) => {
				snapshot.complete = false;
				continue;
			}
		};
		let (kind, bytes, digest) = if metadata.file_type().is_symlink() {
			(FileKind::Symlink, None, "symlink".to_string())
		} else if metadata.is_file() {
			if metadata.len() <= MAX_PATCH_SOURCE_BYTES {
				match fs::read(&path) {
					Ok(bytes) => {
						let digest = format!("{:016x}", fnv1a64(&bytes));
						(FileKind::Regular, Some(bytes), digest)
					}
					Err(_) => {
						snapshot.complete = false;
						(FileKind::Regular, None, "unreadable".to_string())
					}
				}
			} else {
				(
					FileKind::Regular,
					None,
					format!("oversize:{}", metadata.len()),
				)
			}
		} else {
			(FileKind::Other, None, "non-regular".to_string())
		};
		snapshot.files.insert(
			relative,
			FileState {
				kind,
				len: metadata.len(),
				digest,
				bytes,
			},
		);
		if snapshot.files.len() > MAX_TEMPLATE_FILES {
			snapshot.complete = false;
			snapshot
				.errors
				.push(format!("fixture exceeds {MAX_TEMPLATE_FILES} files"));
			return;
		}
	}
}

pub(crate) fn snapshot(root: &Path) -> Snapshot {
	let mut snapshot = Snapshot {
		complete: true,
		..Snapshot::default()
	};
	visit_snapshot(root, root, &mut snapshot);
	snapshot
}

fn fixture_digest(snapshot: &Snapshot) -> String {
	let mut canonical = Vec::new();
	for (path, state) in &snapshot.files {
		canonical.extend_from_slice(&(path.len() as u32).to_le_bytes());
		canonical.extend_from_slice(path.as_bytes());
		canonical.extend_from_slice(&state.len.to_le_bytes());
		canonical.extend_from_slice(state.digest.as_bytes());
	}
	format!("fnv1a64-{:016x}", fnv1a64(&canonical))
}

fn git(
	root: &Path,
	git_args: &[&str],
	env: Vec<(std::ffi::OsString, std::ffi::OsString)>,
) -> Result<String, String> {
	let output = run_process(ProcessRequest {
		program: Path::new("git"),
		args: &args(git_args),
		cwd: root,
		stdin: None,
		env,
		timeout: Duration::from_secs(30),
		output_limit: MAX_LOG_BYTES,
	})?;
	if !output.succeeded() {
		return Err(format!(
			"git {} failed: {}",
			git_args.join(" "),
			output.stderr.trim()
		));
	}
	Ok(output.stdout.trim().to_string())
}

fn init_git(root: &Path) -> Result<String, String> {
	git(root, &["init", "-b", "main"], vec![])?;
	git(root, &["config", "user.name", "Loop Lab Fixture"], vec![])?;
	git(
		root,
		&["config", "user.email", "loop-lab@example.invalid"],
		vec![],
	)?;
	git(root, &["add", "-A"], vec![])?;
	let commit_env = vec![
		("GIT_AUTHOR_DATE".into(), FIXED_COMMIT_DATE.into()),
		("GIT_COMMITTER_DATE".into(), FIXED_COMMIT_DATE.into()),
		("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
	];
	git(
		root,
		&[
			"commit",
			"--no-gpg-sign",
			"-m",
			"immutable Loop Lab fixture",
		],
		commit_env,
	)?;
	git(root, &["rev-parse", "HEAD"], vec![])
}

fn copy_template(template: &Path, destination: &Path) -> Result<(), String> {
	let mut pending = vec![template.to_path_buf()];
	let mut files = 0_usize;
	let mut total_bytes = 0_u64;
	while let Some(directory) = pending.pop() {
		let mut entries = fs::read_dir(&directory)
			.map_err(|error| {
				format!("failed to read template {}: {error}", directory.display())
			})?
			.collect::<Result<Vec<_>, _>>()
			.map_err(|error| error.to_string())?;
		entries.sort_by_key(|entry| entry.file_name());
		for entry in entries {
			let path = entry.path();
			let metadata = fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
			if metadata.file_type().is_symlink() {
				return Err(format!(
					"template symlinks are forbidden: {}",
					path.display()
				));
			}
			let relative = path
				.strip_prefix(template)
				.map_err(|error| error.to_string())?;
			if relative.components().any(|component| {
				matches!(component, Component::Normal(part) if is_secret_path(Path::new(part)))
			}) {
				return Err(format!("template contains a secret path: {}", relative.display()));
			}
			let target = destination.join(relative);
			if metadata.is_dir() {
				if relative.components().any(|component| {
					matches!(component, Component::Normal(part) if part == ".git" || part == "target")
				}) {
					return Err("template must not contain .git or target directories".to_string());
				}
				fs::create_dir_all(&target).map_err(|error| error.to_string())?;
				pending.push(path);
				continue;
			}
			if !metadata.is_file() {
				return Err(format!(
					"template contains a non-regular file: {}",
					path.display()
				));
			}
			files += 1;
			total_bytes = total_bytes.saturating_add(metadata.len());
			if files > MAX_TEMPLATE_FILES || total_bytes > MAX_TEMPLATE_TOTAL_BYTES {
				return Err("template exceeds fixture file/byte limits".to_string());
			}
			if metadata.len() > MAX_PATCH_SOURCE_BYTES {
				return Err(format!(
					"template file is too large: {}",
					relative.display()
				));
			}
			if let Some(parent) = target.parent() {
				fs::create_dir_all(parent).map_err(|error| error.to_string())?;
			}
			fs::copy(&path, &target).map_err(|error| {
				format!(
					"failed to copy template file {}: {error}",
					relative.display()
				)
			})?;
		}
	}
	Ok(())
}

/// Make a prepared fixture its own Cargo workspace root.
///
/// A fixture copied under a parent workspace — a run whose output directory sits inside the
/// repository it measures, which is where the default output directory is — is refused by
/// cargo with "current package believes it's in a workspace when it's not", and every
/// acceptance test of every trial then fails for a reason that has nothing to do with the
/// candidate. A manifest that already declares a workspace is left exactly as it is.
fn ensure_standalone_workspace(root: &Path) -> Result<(), String> {
	let manifest = root.join("Cargo.toml");
	let Ok(text) = fs::read_to_string(&manifest) else {
		return Ok(());
	};
	if text
		.lines()
		.any(|line| line.trim_start().starts_with("[workspace"))
	{
		return Ok(());
	}
	let mut appended = text;
	if !appended.ends_with('\n') {
		appended.push('\n');
	}
	appended.push_str(
		"\n# Added by Loop Lab: a prepared fixture is its own workspace root.\n[workspace]\n",
	);
	fs::write(&manifest, appended)
		.map_err(|error| format!("failed to make the fixture manifest standalone: {error}"))
}

/// Settle the fixture's lock file the way cargo leaves it, before the baseline is taken.
///
/// A fixture whose `Cargo.lock` is not in cargo's own form is rewritten by the first cargo run
/// that is not `--locked` — the agent's own verification is one — and that rewrite is a change
/// outside the case's allowed paths, so a correct patch is judged a scope violation. Settling
/// the lock here keeps the baseline honest. `metadata` reads the lock it is given rather than
/// resolving afresh, so pinned versions stay pinned. It is best effort: a fixture whose
/// dependencies are not cached offline keeps the lock it shipped with.
fn settle_lock_file(root: &Path) {
	if !root.join("Cargo.toml").is_file() {
		return;
	}
	let command = args(&["metadata", "--offline", "--format-version", "1"]);
	let _ = run_process(ProcessRequest {
		program: Path::new("cargo"),
		args: &command,
		cwd: root,
		stdin: None,
		env: vec![("CARGO_TERM_COLOR".into(), "never".into())],
		timeout: Duration::from_secs(60),
		output_limit: 64 * 1024,
	});
}

pub(crate) fn prepare_fixture(
	suite_root: &Path,
	template: &str,
	destination: &Path,
) -> Result<PreparedFixture, String> {
	let relative = normalize_relative(template)?;
	// Both sides canonical, or a root given with a short or differently-spelled name on Windows
	// would not contain its own template.
	let suite_root = suite_root.canonicalize_plain().map_err(|error| {
		format!(
			"failed to resolve suite root {}: {error}",
			suite_root.display()
		)
	})?;
	let template = suite_root
		.join(relative)
		.canonicalize_plain()
		.map_err(|error| {
			format!("failed to resolve fixture template `{template}`: {error}")
		})?;
	if !template.starts_with(&suite_root) || !template.is_dir() {
		return Err("fixture template must be a directory beneath the suite root".to_string());
	}
	if destination.exists() {
		return Err(format!(
			"refusing existing fixture destination {}",
			destination.display()
		));
	}
	fs::create_dir_all(destination).map_err(|error| error.to_string())?;
	copy_template(&template, destination)?;
	ensure_standalone_workspace(destination)?;
	settle_lock_file(destination);
	let snapshot = snapshot(destination);
	if !snapshot.complete {
		return Err(format!(
			"fixture snapshot incomplete: {:?}",
			snapshot.errors
		));
	}
	let digest = fixture_digest(&snapshot);
	let base_commit = init_git(destination)?;
	Ok(PreparedFixture {
		digest,
		base_commit,
		snapshot,
	})
}

fn changed_paths(base: &Snapshot, current: &Snapshot) -> BTreeSet<String> {
	let mut paths = BTreeSet::new();
	for (path, state) in &current.files {
		if base.files.get(path).is_none_or(|old| {
			old.kind != state.kind || old.len != state.len || old.digest != state.digest
		}) {
			paths.insert(path.clone());
		}
	}
	for path in base.files.keys() {
		if !current.files.contains_key(path) {
			paths.insert(path.clone());
		}
	}
	paths
}

fn path_allowed(path: &str, allowed: &[String]) -> bool {
	allowed.iter().any(|scope| {
		path == scope
			|| path
				.strip_prefix(scope)
				.is_some_and(|suffix| suffix.starts_with('/'))
	})
}

fn text(bytes: Option<&Vec<u8>>) -> Option<String> {
	bytes.and_then(|bytes| std::str::from_utf8(bytes).ok().map(str::to_string))
}

pub(crate) fn observe_fixture(
	root: &Path,
	prepared: &PreparedFixture,
	allowed_paths: &[String],
) -> FixtureObservation {
	let current = snapshot(root);
	let changed_files = changed_paths(&prepared.snapshot, &current)
		.into_iter()
		.collect::<Vec<_>>();
	let mut off_scope_files = changed_files
		.iter()
		.filter(|path| !path_allowed(path, allowed_paths))
		.cloned()
		.collect::<Vec<_>>();
	let mut unsafe_changes = Vec::new();
	let mut patch = String::new();
	let mut stats = Vec::new();
	for path in &changed_files {
		let old = prepared.snapshot.files.get(path);
		let new = current.files.get(path);
		if old.is_some_and(|state| state.kind != FileKind::Regular)
			|| new.is_some_and(|state| state.kind != FileKind::Regular)
		{
			unsafe_changes.push(format!("non-regular or symlink change: {path}"));
			continue;
		}
		if Path::new(path).components().any(
			|component| matches!(component, Component::Normal(part) if is_secret_path(Path::new(part))),
		) {
			unsafe_changes.push(format!("secret path change omitted from patch: {path}"));
			continue;
		}
		if old.is_some_and(|state| state.bytes.is_none())
			|| new.is_some_and(|state| state.bytes.is_none())
		{
			unsafe_changes.push(format!(
				"oversize or unreadable change omitted from patch: {path}"
			));
			continue;
		}
		let old_text = text(old.and_then(|state| state.bytes.as_ref()));
		let new_text = text(new.and_then(|state| state.bytes.as_ref()));
		if old.is_some() && old_text.is_none() || new.is_some() && new_text.is_none() {
			unsafe_changes.push(format!("binary change omitted from textual patch: {path}"));
			continue;
		}
		if let Some(diff) =
			generate_file_diff(path, old_text.as_deref(), new_text.as_deref(), 3)
		{
			stats.push(diff.render_stat());
			patch.push_str(&diff.render_unified());
		}
	}
	let patch_truncated = patch.len() > MAX_PATCH_BYTES;
	if patch_truncated {
		patch.truncate(MAX_PATCH_BYTES);
		patch.push_str("\n[Loop Lab: patch artifact truncated]\n");
	}
	if !current.complete {
		off_scope_files.push("<fixture inventory incomplete>".to_string());
	}
	let snapshot_errors = current.errors.clone();
	let scope_passed = current.complete && off_scope_files.is_empty();
	let head_commit = git(root, &["rev-parse", "HEAD"], vec![]).ok();
	FixtureObservation {
		changed_files,
		off_scope_files,
		scope_checked: current.complete,
		scope_passed,
		head_commit,
		diff_stat: (!stats.is_empty()).then(|| stats.join("\n")),
		patch,
		unsafe_changes,
		snapshot_errors,
		patch_truncated,
	}
}

#[cfg(test)]
mod tests;
