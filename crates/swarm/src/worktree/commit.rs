//! Staging, committing, and revision/diff snapshot capture for isolated worker worktrees.

use std::{
	collections::{BTreeSet, VecDeque},
	fs,
	path::{Component, Path},
	sync::{LazyLock, Mutex},
};

use refinery_base::Error;
use refinery_base::error::Context as _;
use refinery_base::paths::CanonicalizeExt;
use refinery_tools::{
	checkpoint::MAX_CHECKPOINT_FILE_BYTES,
	workspace::{IGNORED_DIRS, is_secret_path},
};

use super::{
	git::{GIT_ADMIN_LOCK, run_git},
	repo::resolve_repo_layout,
	status::{
		head_commit_sha, inspect_host_patch_status, porcelain_is_unmerged, summarize_status,
	},
	types::{
		HostPatchOutcome, HostPatchPlan, HostPatchVerification, TaskWorktree,
		WorktreeCommitOutcome,
	},
};
use refinery_base::build_info::{
	SourceRevision, compare_source_revisions, source_revision_at,
};

const MAX_COMMIT_SNAPSHOTS: usize = 256;

/// Captured revision and diff telemetry from a worker worktree at terminal transition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeRevisionSnapshot {
	pub base_revision: String,
	pub head_revision: Option<String>,
	/// Repository-relative changed file paths.
	pub changed_files: Vec<String>,
	pub diff_stat: Option<String>,
}

static WORKTREE_COMMIT_SNAPSHOTS: LazyLock<
	Mutex<VecDeque<(String, WorktreeRevisionSnapshot)>>,
> = LazyLock::new(|| Mutex::new(VecDeque::new()));

fn record_commit_snapshot(branch: String, snapshot: WorktreeRevisionSnapshot) {
	if let Ok(mut queue) = WORKTREE_COMMIT_SNAPSHOTS.lock() {
		queue.retain(|(existing, _)| existing != &branch);
		if queue.len() >= MAX_COMMIT_SNAPSHOTS {
			queue.pop_front();
		}
		queue.push_back((branch, snapshot));
	}
}

/// Pop a cached commit snapshot recorded by [`commit_worktree_changes`] for `branch`.
pub fn take_worktree_commit_snapshot(branch: &str) -> Option<WorktreeRevisionSnapshot> {
	let mut queue = WORKTREE_COMMIT_SNAPSHOTS.lock().ok()?;
	let pos = queue.iter().position(|(b, _)| b == branch)?;
	queue.remove(pos).map(|(_, snap)| snap)
}

/// Inspect a preserved worktree (for example on worker failure or cancellation) without committing.
pub fn inspect_uncommitted_worktree(wt: &TaskWorktree) -> WorktreeRevisionSnapshot {
	if !wt.worktree_git_root.exists() {
		return WorktreeRevisionSnapshot {
			base_revision: wt.base_commit.clone(),
			head_revision: None,
			changed_files: Vec::new(),
			diff_stat: None,
		};
	}

	let head_sha = head_commit_sha(&wt.worktree_git_root).ok();
	let mut changed = Vec::new();
	if let Ok(committed_raw) = run_git(
		&wt.worktree_git_root,
		&["diff", "--name-only", &wt.base_commit],
	) {
		for line in committed_raw
			.lines()
			.map(str::trim)
			.filter(|l| !l.is_empty())
		{
			if !changed.iter().any(|existing| existing == line) {
				changed.push(line.to_string());
			}
		}
	}
	if let Ok(untracked_raw) = run_git(
		&wt.worktree_git_root,
		&["ls-files", "--others", "--exclude-standard"],
	) {
		for line in untracked_raw
			.lines()
			.map(str::trim)
			.filter(|l| !l.is_empty())
		{
			if !changed.iter().any(|existing| existing == line) {
				changed.push(line.to_string());
			}
		}
	}

	let diff_stat = run_git(&wt.worktree_git_root, &["diff", "--stat", &wt.base_commit])
		.ok()
		.map(|s| s.trim().to_string())
		.filter(|s| !s.is_empty());

	WorktreeRevisionSnapshot {
		base_revision: wt.base_commit.clone(),
		head_revision: head_sha,
		changed_files: changed,
		diff_stat,
	}
}

/// Stage and commit any dirty edits in `wt` onto `wt.branch`, returning changed file paths and diffstat.
pub fn commit_worktree_changes(
	wt: &TaskWorktree,
	commit_subject: &str,
) -> Result<WorktreeCommitOutcome, Error> {
	let status = run_git(&wt.worktree_git_root, &["status", "--porcelain"])?;
	if !status.trim().is_empty() {
		run_git(&wt.worktree_git_root, &["add", "-A"])?;
		let subject = commit_subject
			.lines()
			.next()
			.unwrap_or("loop: polecat task")
			.trim();
		let msg = if subject.is_empty() {
			format!("loop(task-{}): apply worker changes", wt.slug)
		} else {
			subject.to_string()
		};
		run_git(
			&wt.worktree_git_root,
			&[
				"-c",
				"user.name=loop-polecat",
				"-c",
				"user.email=polecat@refinery.local",
				"commit",
				"--no-gpg-sign",
				"-m",
				&msg,
			],
		)?;
	}

	let head_sha = head_commit_sha(&wt.worktree_git_root)?;

	if head_sha == wt.base_commit {
		record_commit_snapshot(
			wt.branch.clone(),
			WorktreeRevisionSnapshot {
				base_revision: wt.base_commit.clone(),
				head_revision: Some(head_sha),
				changed_files: Vec::new(),
				diff_stat: None,
			},
		);
		return Ok(WorktreeCommitOutcome::NoChanges);
	}

	let names_raw = run_git(
		&wt.worktree_git_root,
		&[
			"diff",
			"--name-only",
			&format!("{}..{}", wt.base_commit, head_sha),
		],
	)?;
	let changed_files: Vec<String> = names_raw
		.lines()
		.map(str::trim)
		.filter(|l| !l.is_empty())
		.map(str::to_string)
		.collect();

	let diff_stat = run_git(
		&wt.worktree_git_root,
		&[
			"diff",
			"--stat",
			&format!("{}..{}", wt.base_commit, head_sha),
		],
	)
	.unwrap_or_default();

	record_commit_snapshot(
		wt.branch.clone(),
		WorktreeRevisionSnapshot {
			base_revision: wt.base_commit.clone(),
			head_revision: Some(head_sha.clone()),
			changed_files: changed_files.clone(),
			diff_stat: if diff_stat.trim().is_empty() {
				None
			} else {
				Some(diff_stat.clone())
			},
		},
	);

	Ok(WorktreeCommitOutcome::Committed {
		branch: wt.branch.clone(),
		commit_sha: head_sha,
		changed_files,
		diff_stat,
	})
}

// ── Root-only host patch landing (Git-only core) ─────────────────────────────

const MAX_HOST_PATCH_MESSAGE_CHARS: usize = 200;
const MAX_HOST_PATCH_REPORTED_FILES: usize = 64;
const MAX_HOST_PATCH_DIFFSTAT_CHARS: usize = 4000;

/// Validate and normalize a bounded, single-line host patch commit message.
pub fn validate_host_patch_message(message: &str) -> Result<String, Error> {
	let subject = message.trim();
	if subject.is_empty() {
		return Err("commit message must not be empty".into());
	}
	if subject.chars().count() > MAX_HOST_PATCH_MESSAGE_CHARS {
		return Err(format!(
			"commit message exceeds {MAX_HOST_PATCH_MESSAGE_CHARS} characters"
		)
		.into());
	}
	if subject.chars().any(char::is_control) {
		return Err("commit message must be a single line without control characters".into());
	}
	Ok(subject.to_string())
}

fn bounded_paths(paths: &[String]) -> String {
	const SHOWN: usize = 8;
	let shown = paths.len().min(SHOWN);
	let mut text = paths[..shown].join(", ");
	if paths.len() > shown {
		text.push_str(&format!(", ... +{} more", paths.len() - shown));
	}
	if text.is_empty() {
		text.push_str("(none)");
	}
	text
}

fn path_has_symlink_or_secret_component(
	workspace_root: &Path,
	rel: &str,
) -> Result<(), Error> {
	if rel.is_empty() || rel == "." || Path::new(rel).is_absolute() {
		return Err(format!("unsafe dirty path in host patch: '{rel}'").into());
	}
	let mut current = workspace_root.to_path_buf();
	for component in Path::new(rel).components() {
		match component {
			Component::Normal(segment) => {
				current.push(segment);
				if is_secret_path(&current) {
					return Err(format!(
						"host patch refuses secret/suspect dirty path '{}'",
						current
							.strip_prefix(workspace_root)
							.unwrap_or(&current)
							.display()
					)
					.into());
				}
				if let Ok(meta) = fs::symlink_metadata(&current)
					&& meta.file_type().is_symlink()
				{
					return Err(format!(
						"host patch refuses symlink dirty path '{}'",
						current
							.strip_prefix(workspace_root)
							.unwrap_or(&current)
							.display()
					)
					.into());
				}
			}
			Component::CurDir => {}
			_ => return Err(format!("unsafe dirty path in host patch: '{rel}'").into()),
		}
	}
	Ok(())
}

/// True when a dirty workspace path is eligible for a full checkpoint snapshot.
///
/// Mirrors the full-checkpoint collector: regular non-secret files under the size cap, outside
/// ignored directories. Deleted paths and symlinks are intentionally not snapshot-eligible.
pub fn host_patch_checkpoint_eligible(workspace_root: &Path, rel: &str) -> bool {
	if rel.is_empty() || rel == "." || Path::new(rel).is_absolute() {
		return false;
	}
	if rel
		.split('/')
		.any(|segment| IGNORED_DIRS.contains(&segment))
	{
		return false;
	}
	if path_has_symlink_or_secret_component(workspace_root, rel).is_err() {
		return false;
	}
	let absolute = workspace_root.join(rel);
	match fs::symlink_metadata(&absolute) {
		Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
			meta.len() <= MAX_CHECKPOINT_FILE_BYTES
		}
		_ => false,
	}
}

/// Capture a read-only landing plan for the given (injectable) workspace root.
pub fn plan_host_patch(workspace_root: &Path) -> Result<HostPatchPlan, Error> {
	let workspace = workspace_root
		.canonicalize_plain()
		.context("failed to canonicalize host workspace")?;
	let layout = resolve_repo_layout(&workspace)?;
	if workspace != layout.git_root && !workspace.starts_with(&layout.git_root) {
		return Err("host workspace is outside the resolved Git repository".into());
	}
	let status = inspect_host_patch_status(&workspace, &layout)?;
	let mut dirty = BTreeSet::new();
	for (code, rel) in &status.entries {
		if porcelain_is_unmerged(code) {
			return Err(format!(
				"host patch refuses unmerged path '{rel}'; resolve the conflict first"
			)
			.into());
		}
		dirty.insert(rel.clone());
	}
	let dirty: Vec<String> = dirty.into_iter().collect();
	if status.branch.trim().is_empty() || status.branch == "HEAD" {
		return Err("host patch requires an attached HEAD".into());
	}
	Ok(HostPatchPlan {
		workspace_root: workspace,
		git_root: layout.git_root,
		crate_rel_path: layout.crate_rel_path,
		head: status.head,
		branch: status.branch,
		relevant_status: status.relevant_status,
		dirty,
		staged_in_workspace: status.staged_in_workspace,
		staged_outside_workspace: status.staged_outside_workspace,
	})
}

fn validate_host_patch_plan(plan: &HostPatchPlan) -> Result<(), Error> {
	if plan.dirty.is_empty() {
		return Err("host patch refused: workspace has no changes to commit".into());
	}
	if !plan.staged_in_workspace.is_empty() {
		return Err(format!(
			"host patch refuses unsafe pre-staged overlap inside workspace: {}; unstage or commit those changes first",
			bounded_paths(&plan.staged_in_workspace)
		).into());
	}
	for rel in &plan.dirty {
		path_has_symlink_or_secret_component(&plan.workspace_root, rel)?;
	}
	Ok(())
}

fn ensure_plan_unchanged(
	before: &HostPatchPlan,
	after: &HostPatchPlan,
	phase: &str,
) -> Result<(), Error> {
	if after.head != before.head {
		return Err(format!(
			"HEAD moved from `{}` to `{}` during {phase}; refusing host patch",
			&before.head[..before.head.len().min(12)],
			&after.head[..after.head.len().min(12)]
		)
		.into());
	}
	if after.branch != before.branch {
		return Err(format!("branch changed during {phase}; refusing host patch").into());
	}
	if after.relevant_status != before.relevant_status {
		return Err(format!(
			"workspace dirty/staged state changed during {phase} ({}); refusing host patch",
			summarize_status(&after.relevant_status.replace('\0', "\n"))
		)
		.into());
	}
	if after.staged_in_workspace != before.staged_in_workspace
		|| after.staged_outside_workspace != before.staged_outside_workspace
	{
		return Err(
			format!("staged paths changed during {phase}; refusing host patch").into(),
		);
	}
	Ok(())
}

fn normalize_changed_path(raw: &str, plan: &HostPatchPlan) -> String {
	let clean = raw.replace('\\', "/").trim_start_matches("./").to_string();
	let prefix = plan
		.crate_rel_path
		.to_string_lossy()
		.replace('\\', "/")
		.trim_matches('/')
		.to_string();
	if !prefix.is_empty()
		&& let Some(rest) = clean.strip_prefix(&format!("{prefix}/"))
	{
		return rest.to_string();
	}
	clean
}

/// Land a verified host patch using only fixed Git operations.
///
/// `checkpoint` is invoked once, after the already-verified boundary and before any Git mutation,
/// so callers can save a full checkpoint and prove coverage without this core depending on host
/// tools or async Cargo. Tests inject a trivial checkpoint callback around temporary repositories.
pub fn land_verified_host_patch<F>(
	workspace_root: &Path,
	message: &str,
	verification: &HostPatchVerification,
	expected_source_revision: &SourceRevision,
	checkpoint: F,
) -> Result<HostPatchOutcome, Error>
where
	F: FnOnce(&HostPatchPlan) -> Result<String, Error>,
{
	land_verified_host_patch_with_source_reader(
		workspace_root,
		message,
		verification,
		expected_source_revision,
		checkpoint,
		source_revision_at,
	)
}

/// Internal source-reader seam for hermetic Git-core tests. Production callers use the
/// mandatory-revision wrapper above and the real package fingerprint algorithm.
pub(super) fn land_verified_host_patch_with_source_reader<F, S>(
	workspace_root: &Path,
	message: &str,
	verification: &HostPatchVerification,
	expected_source_revision: &SourceRevision,
	checkpoint: F,
	source_reader: S,
) -> Result<HostPatchOutcome, Error>
where
	F: FnOnce(&HostPatchPlan) -> Result<String, Error>,
	S: Fn(&Path) -> Option<SourceRevision>,
{
	let subject = validate_host_patch_message(message)?;
	let verified_badge = verification.badge().to_string();

	let initial = plan_host_patch(workspace_root)?;
	validate_host_patch_plan(&initial)?;

	// Verification happened in the caller (fmt may have edited files), so re-plan and prove that
	// HEAD and the relevant dirty/staged state stayed stable across it.
	let post_verify = plan_host_patch(workspace_root)?;
	ensure_plan_unchanged(&initial, &post_verify, "verification")?;
	validate_host_patch_plan(&post_verify)?;

	let checkpoint_name = checkpoint(&post_verify)?;
	if checkpoint_name.trim().is_empty() {
		return Err("host patch checkpoint callback returned an empty name".into());
	}

	// Serialize ref/index mutations with the other worktree admin operations.
	let _admin_guard = GIT_ADMIN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let pre_commit = plan_host_patch(workspace_root)?;
	ensure_plan_unchanged(&post_verify, &pre_commit, "checkpointing")?;
	validate_host_patch_plan(&pre_commit)?;
	let live_head = head_commit_sha(&pre_commit.git_root)?;
	if live_head != pre_commit.head {
		return Err("HEAD moved immediately before host patch commit; refusing".into());
	}

	run_git(&pre_commit.workspace_root, &["add", "-A", "--", "."])?;
	// The caller proved tracker/current equality before checkpointing. Recheck after
	// staging and all plan/HEAD checks so even an untracked external edit cannot be
	// committed as the source revision that was actually verified.
	let current_source = source_reader(workspace_root).ok_or_else(|| {
		"host patch source revision is unavailable immediately before commit; refusing"
			.to_string()
	})?;
	if compare_source_revisions(Some(expected_source_revision), Some(&current_source))
		!= Some(true)
	{
		return Err(format!(
			"host patch source drift immediately before commit: verified={} current={}",
			expected_source_revision.fingerprint, current_source.fingerprint
		)
		.into());
	}
	run_git(
		&pre_commit.workspace_root,
		&[
			"-c",
			"user.name=loop-polecat",
			"-c",
			"user.email=polecat@refinery.local",
			"commit",
			"--no-gpg-sign",
			"--only",
			"-m",
			&subject,
			"--",
			".",
		],
	)?;

	let committed_head = head_commit_sha(&pre_commit.git_root)?;
	if committed_head == pre_commit.head {
		return Err("host patch commit reported success but HEAD did not move".into());
	}

	let after = plan_host_patch(workspace_root)?;
	if after.head != committed_head {
		return Err(format!(
			"HEAD moved after host patch commit (`{}` -> `{}`); commit result is not trustworthy",
			&committed_head[..committed_head.len().min(12)],
			&after.head[..after.head.len().min(12)]
		)
		.into());
	}
	if !after.relevant_status.is_empty() {
		return Err(format!(
			"host patch committed `{committed_head}` but workspace paths are still dirty ({}); treating as failure",
			summarize_status(&after.relevant_status.replace('\0', "\n"))
		).into());
	}
	if after.staged_outside_workspace != pre_commit.staged_outside_workspace {
		return Err(format!(
			"host patch committed `{committed_head}` but unrelated staged paths changed ({}); treating as failure",
			bounded_paths(&after.staged_outside_workspace)
		).into());
	}

	let range = format!("{}..{}", pre_commit.head, committed_head);
	let names_raw = run_git(
		&pre_commit.workspace_root,
		&["diff", "--relative", "--name-only", &range, "--", "."],
	)?;
	let mut changed_files: Vec<String> = names_raw
		.lines()
		.map(str::trim)
		.filter(|line| !line.is_empty())
		.map(|line| normalize_changed_path(line, &pre_commit))
		.collect();
	changed_files.sort();
	changed_files.dedup();
	if changed_files.is_empty() {
		return Err(format!(
			"host patch committed `{committed_head}` but no workspace files changed; treating as failure"
		).into());
	}
	let changed_file_count = changed_files.len();
	let changed_files_omitted =
		changed_file_count.saturating_sub(MAX_HOST_PATCH_REPORTED_FILES);
	changed_files.truncate(MAX_HOST_PATCH_REPORTED_FILES);

	let raw_stat = run_git(
		&pre_commit.workspace_root,
		&["diff", "--relative", "--stat", &range, "--", "."],
	)
	.unwrap_or_default();
	let mut diff_stat = raw_stat.trim().to_string();
	if diff_stat.chars().count() > MAX_HOST_PATCH_DIFFSTAT_CHARS {
		diff_stat = diff_stat
			.chars()
			.take(MAX_HOST_PATCH_DIFFSTAT_CHARS)
			.collect();
		diff_stat.push_str("\n... (diffstat truncated)");
	}

	Ok(HostPatchOutcome {
		commit_sha: committed_head,
		branch: pre_commit.branch,
		checkpoint_name,
		changed_file_count,
		changed_files,
		changed_files_omitted,
		diff_stat,
		verified_badge,
		source_revision: expected_source_revision.clone(),
	})
}
