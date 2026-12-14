//! Read-only Git status/HEAD queries and dirty-baseline diffing for worktrees or host checkouts.

use std::{
	collections::{BTreeSet, HashMap},
	fs,
	path::Path,
	process::{Command, Stdio},
};

use super::{
	RepoLayout, commit::WorktreeRevisionSnapshot, git::run_git, repo::resolve_repo_layout,
};
use refinery_base::Error;
use refinery_base::error::Context as _;

const MAX_FINGERPRINT_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileFingerprint {
	status_code: String,
	len: Option<u64>,
	fnv64: Option<u64>,
}

/// Pre-task snapshot of a potentially dirty host checkout for `worktree = false` delta attribution.
#[derive(Debug, Clone)]
pub struct HostDirtyBaseline {
	pub base_revision: Option<String>,
	entries: HashMap<String, FileFingerprint>,
}

fn fnv1a64(bytes: &[u8]) -> u64 {
	let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
	for &b in bytes {
		hash ^= u64::from(b);
		hash = hash.wrapping_mul(0x0100_0000_01b3);
	}
	hash
}

fn parse_porcelain_paths(raw: &str) -> Vec<(String, String)> {
	let mut out = Vec::new();
	for line in raw.lines() {
		if line.len() < 4 {
			continue;
		}
		let status = line[..2].to_string();
		let rest = line[3..].trim();
		if rest.is_empty() {
			continue;
		}
		let path_part = if let Some((_, dst)) = rest.split_once(" -> ") {
			dst.trim()
		} else {
			rest
		};
		let unquoted = path_part.trim_matches('"').to_string();
		if !unquoted.is_empty() {
			out.push((status, unquoted));
		}
	}
	out
}

/// Split a porcelain status into tracked/staged changes (` XY`, `??` excluded) and untracked
/// (`??`) repository-relative paths. Used for bounded integration snapshots; no Git mutation.
pub(crate) fn classify_porcelain_paths(raw: &str) -> (Vec<String>, Vec<String>) {
	let mut changed = Vec::new();
	let mut untracked = Vec::new();
	for (code, path) in parse_porcelain_paths(raw) {
		if code.contains("?") {
			untracked.push(path);
		} else {
			changed.push(path);
		}
	}
	(changed, untracked)
}

fn collect_porcelain_map(git_root: &Path) -> Result<HashMap<String, FileFingerprint>, Error> {
	let status_raw = worktree_status(git_root)?;
	let mut map = HashMap::new();
	for (code, repo_rel) in parse_porcelain_paths(&status_raw) {
		let abs = git_root.join(&repo_rel);
		let (len, digest) = match fs::metadata(&abs) {
			Ok(meta) if meta.is_file() => {
				let size = meta.len();
				let hash = if size <= MAX_FINGERPRINT_BYTES {
					fs::read(&abs).ok().map(|b| fnv1a64(&b))
				} else {
					None
				};
				(Some(size), hash)
			}
			_ => (None, None),
		};
		map.insert(
			repo_rel,
			FileFingerprint {
				status_code: code,
				len,
				fnv64: digest,
			},
		);
	}
	Ok(map)
}

/// Capture the host repository's `HEAD` and dirty-file fingerprints before a host worker runs.
pub fn capture_host_baseline(host_workspace: &Path) -> Option<HostDirtyBaseline> {
	let layout = resolve_repo_layout(host_workspace).ok()?;
	let base_revision = head_commit_sha(&layout.git_root).ok();
	let entries = collect_porcelain_map(&layout.git_root).ok()?;
	Some(HostDirtyBaseline {
		base_revision,
		entries,
	})
}

/// Compute files changed on the host checkout relative to `baseline` without requiring a clean host.
pub fn diff_host_baseline(
	host_workspace: &Path,
	baseline: Option<&HostDirtyBaseline>,
) -> Option<WorktreeRevisionSnapshot> {
	let layout = resolve_repo_layout(host_workspace).ok()?;
	let head_revision = head_commit_sha(&layout.git_root).ok();
	let base_revision = baseline
		.and_then(|b| b.base_revision.clone())
		.or_else(|| head_revision.clone())
		.unwrap_or_default();

	let current = collect_porcelain_map(&layout.git_root).ok()?;
	let mut changed_repo_paths = BTreeSet::new();

	if let (Some(base_sha), Some(head_sha)) = (
		baseline.and_then(|b| b.base_revision.as_deref()),
		head_revision.as_deref(),
	) && base_sha != head_sha
		&& let Ok(committed) = run_git(
			&layout.git_root,
			&["diff", "--name-only", &format!("{base_sha}..{head_sha}")],
		) {
		for line in committed.lines().map(str::trim).filter(|l| !l.is_empty()) {
			changed_repo_paths.insert(line.to_string());
		}
	}

	if let Some(base) = baseline {
		for (path, fp) in &current {
			if base.entries.get(path) != Some(fp) {
				changed_repo_paths.insert(path.clone());
			}
		}
		for path in base.entries.keys() {
			if !current.contains_key(path) {
				changed_repo_paths.insert(path.clone());
			}
		}
	} else {
		for path in current.keys() {
			changed_repo_paths.insert(path.clone());
		}
	}

	let changed_files: Vec<String> = changed_repo_paths.into_iter().collect();
	let diff_stat = if changed_files.is_empty() {
		None
	} else {
		let mut args = vec!["diff", "--stat", "HEAD", "--"];
		for file in &changed_files {
			args.push(file.as_str());
		}
		run_git(&layout.git_root, &args)
			.ok()
			.map(|s| s.trim().to_string())
			.filter(|s| !s.is_empty())
	};

	Some(WorktreeRevisionSnapshot {
		base_revision,
		head_revision,
		changed_files,
		diff_stat,
	})
}

/// Returns `true` when `git_root` has no staged or unstaged modifications to tracked files.
pub fn is_tracked_tree_clean(git_root: &Path) -> Result<bool, Error> {
	let out = run_git(git_root, &["status", "--porcelain", "--untracked-files=no"])?;
	Ok(out.trim().is_empty())
}

/// Full porcelain status of `git_root`, including staged changes and untracked files.
pub(super) fn worktree_status(git_root: &Path) -> Result<String, Error> {
	run_git(
		git_root,
		&["status", "--porcelain", "--untracked-files=all"],
	)
}

/// Short, single-line summary of a porcelain status for error messages.
pub(super) fn summarize_status(status: &str) -> String {
	let entries: Vec<&str> = status
		.lines()
		.filter(|line| !line.trim().is_empty())
		.collect();
	let shown = entries.len().min(4);
	let mut summary = entries[..shown].join("; ");
	if entries.len() > shown {
		summary.push_str("; ...");
	}
	if summary.is_empty() {
		summary.push_str("(no details)");
	}
	summary
}

/// Return the host's full porcelain status: tracked edits plus untracked non-ignored files.
///
/// Ignored paths (including `.loop-worktrees/` once excluded) are intentionally omitted.
pub fn host_tree_status(git_root: &Path) -> Result<String, Error> {
	run_git(
		git_root,
		&["status", "--porcelain", "--untracked-files=normal"],
	)
}

/// Returns `true` when the host has neither tracked edits nor untracked non-ignored files.
pub fn is_host_tree_clean(git_root: &Path) -> Result<bool, Error> {
	if !is_tracked_tree_clean(git_root)? {
		return Ok(false);
	}
	Ok(host_tree_status(git_root)?.trim().is_empty())
}

/// Resolve current `HEAD` commit SHA in `git_root`.
pub fn head_commit_sha(git_root: &Path) -> Result<String, Error> {
	run_git(git_root, &["rev-parse", "HEAD"])
}

/// Run a fixed porcelain status command without trimming stdout: `status -z` records may
/// legitimately start with a leading status space, which generic `run_git` trimming would break.
fn run_git_status_raw(cwd: &Path, args: &[&str]) -> Result<String, Error> {
	let mut git = Command::new("git");
	// git is not told this run's keys: it inherits only what
	// [`refinery_base::keys::child_environment`] keeps.
	git.env_clear();
	git.envs(refinery_base::keys::child_environment());
	let out = git
		.args(args)
		.current_dir(cwd)
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.output()
		.context(format!("failed to execute `git {}`", args.join(" ")))?;
	if !out.status.success() {
		let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
		return Err(format!(
			"`git {}` failed: {}",
			args.join(" "),
			if stderr.is_empty() {
				String::from_utf8_lossy(&out.stdout).trim().to_string()
			} else {
				stderr
			}
		)
		.into());
	}
	Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// NUL-safe porcelain record used by the root-only host patch guard.
fn parse_porcelain_z(raw: &str) -> Vec<(String, String)> {
	let fields: Vec<&str> = raw.split('\0').filter(|s| !s.is_empty()).collect();
	let mut out = Vec::new();
	let mut idx = 0;
	while idx < fields.len() {
		let field = fields[idx];
		if field.len() < 4 {
			idx += 1;
			continue;
		}
		let code = field[..2].to_string();
		let path = field[3..].to_string();
		if !path.is_empty() {
			out.push((code.clone(), path));
		}
		let renamed = code.as_bytes()[0] == b'R'
			|| code.as_bytes()[1] == b'R'
			|| code.as_bytes()[0] == b'C'
			|| code.as_bytes()[1] == b'C';
		if renamed
			&& let Some(destination) = fields.get(idx + 1)
			&& !destination.is_empty()
		{
			out.push((code, destination.to_string()));
			idx += 2;
		} else {
			idx += 1;
		}
	}
	out
}

/// True for porcelain index statuses that represent an already-staged change.
pub(crate) fn porcelain_is_staged(code: &str) -> bool {
	let bytes = code.as_bytes();
	bytes
		.first()
		.is_some_and(|b| *b != b' ' && *b != b'?' && *b != b'!')
}

/// Unmerged index/worktree entries are never safe for a fixed host patch commit.
pub(crate) fn porcelain_is_unmerged(code: &str) -> bool {
	code.as_bytes().first().is_some_and(|b| *b == b'U')
		|| code.as_bytes().get(1).is_some_and(|b| *b == b'U')
}

fn crate_prefix(layout: &RepoLayout) -> String {
	layout
		.crate_rel_path
		.to_string_lossy()
		.replace('\\', "/")
		.trim_matches('/')
		.to_string()
}

fn is_repo_path_in_workspace(repo_rel: &str, prefix: &str) -> bool {
	if prefix.is_empty() {
		return true;
	}
	repo_rel == prefix || repo_rel.starts_with(&format!("{prefix}/"))
}

/// Convert a repository-relative status path into a path relative to the active workspace.
pub(crate) fn repo_path_for_workspace(
	repo_rel: &str,
	layout: &RepoLayout,
) -> Result<String, Error> {
	let clean = repo_rel
		.replace('\\', "/")
		.trim_start_matches("./")
		.to_string();
	if clean.is_empty() || clean == ".." || clean.starts_with("../") || clean.starts_with('/')
	{
		return Err(
			format!("unsafe repository path in host patch status: '{repo_rel}'").into(),
		);
	}
	let prefix = crate_prefix(layout);
	if prefix.is_empty() {
		return Ok(clean);
	}
	if clean == prefix {
		return Ok(".".to_string());
	}
	if let Some(rest) = clean.strip_prefix(&format!("{prefix}/")) {
		if rest.is_empty() {
			return Err(
				format!("unsafe repository path in host patch status: '{repo_rel}'").into(),
			);
		}
		return Ok(rest.to_string());
	}
	Err(
		format!("host patch status path '{repo_rel}' is outside workspace prefix '{prefix}'")
			.into(),
	)
}

/// Read-only status snapshot of the active primary workspace, restricted to its pathspec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostPatchStatus {
	pub head: String,
	pub branch: String,
	/// NUL-delimited porcelain records from `git status -- .` in the workspace.
	pub relevant_status: String,
	/// `(porcelain code, workspace-relative path)` entries under the workspace pathspec.
	pub entries: Vec<(String, String)>,
	/// Workspace-relative paths already staged before the landing operation.
	pub staged_in_workspace: Vec<String>,
	/// Repository-relative staged paths outside the workspace that must survive untouched.
	pub staged_outside_workspace: Vec<String>,
}

/// Resolve the current branch name, refusing detached `HEAD`.
pub(crate) fn head_branch(git_root: &Path) -> Result<String, Error> {
	let branch =
		run_git(git_root, &["symbolic-ref", "--quiet", "--short", "HEAD"]).map_err(|_| {
			"host patch requires an attached HEAD (detached HEAD is refused)".to_string()
		})?;
	let branch = branch.trim();
	if branch.is_empty() || branch == "HEAD" {
		return Err("host patch requires an attached HEAD (detached HEAD is refused)".into());
	}
	Ok(branch.to_string())
}

/// Capture `HEAD`, branch, relevant dirty set, and unrelated staged paths without mutation.
pub(crate) fn inspect_host_patch_status(
	workspace_root: &Path,
	layout: &RepoLayout,
) -> Result<HostPatchStatus, Error> {
	let relevant_status = run_git_status_raw(
		workspace_root,
		&[
			"status",
			"--porcelain=v1",
			"-z",
			"--untracked-files=all",
			"--",
			".",
		],
	)?;
	let full_status = run_git_status_raw(
		&layout.git_root,
		&["status", "--porcelain=v1", "-z", "--untracked-files=no"],
	)?;
	let head = head_commit_sha(&layout.git_root)?;
	let branch = head_branch(&layout.git_root)?;

	let prefix = crate_prefix(layout);
	let mut entries = Vec::new();
	let mut staged_in_workspace = Vec::new();
	for (code, repo_rel) in parse_porcelain_z(&relevant_status) {
		let ws_rel = repo_path_for_workspace(&repo_rel, layout)?;
		if porcelain_is_staged(&code) && !staged_in_workspace.contains(&ws_rel) {
			staged_in_workspace.push(ws_rel.clone());
		}
		entries.push((code, ws_rel.clone()));
	}
	staged_in_workspace.sort();

	let mut staged_outside_workspace = Vec::new();
	for (code, repo_rel) in parse_porcelain_z(&full_status) {
		if !porcelain_is_staged(&code) || is_repo_path_in_workspace(&repo_rel, &prefix) {
			continue;
		}
		if !staged_outside_workspace.contains(&repo_rel) {
			staged_outside_workspace.push(repo_rel);
		}
	}
	staged_outside_workspace.sort();

	Ok(HostPatchStatus {
		head,
		branch,
		relevant_status,
		entries,
		staged_in_workspace,
		staged_outside_workspace,
	})
}
