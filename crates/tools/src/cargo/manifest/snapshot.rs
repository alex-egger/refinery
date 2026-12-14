//! Git revision identity and workspace content/dirty fingerprinting for verification
//! snapshots.

use std::{
	env,
	path::{Path, PathBuf},
	process::{Command, Stdio},
};

use crate::workspace::VerificationTracker;
use refinery_base::paths::CanonicalizeExt;

use super::hash::{
	Sha256, hash_ancestor_cargo_configs, hash_file_state, hash_workspace_tree_recursive,
};
use super::{RevisionIdentity, WorkspaceVerifySnapshot};

// ── Git + Workspace Content/Dirty Fingerprinting ─────────────────────────────

fn run_git_bytes(cwd: &Path, args: &[&str]) -> Option<Vec<u8>> {
	let mut git = Command::new("git");
	// The child gets the filtered environment, and the one variable git is set on purpose.
	git.env_clear();
	git.envs(refinery_base::keys::child_environment());
	let out = git
		.arg("-C")
		.arg(cwd)
		.args(args)
		.env("GIT_OPTIONAL_LOCKS", "0")
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.output()
		.ok()?;
	out.status.success().then_some(out.stdout)
}

fn run_git_trimmed(cwd: &Path, args: &[&str]) -> Option<String> {
	let bytes = run_git_bytes(cwd, args)?;
	let text = String::from_utf8(bytes).ok()?;
	Some(text.trim().to_string())
}

fn parse_porcelain_z(raw: &[u8]) -> Vec<(String, String)> {
	let mut entries = Vec::new();
	let mut parts = raw.split(|&b| b == 0);
	while let Some(part) = parts.next() {
		if part.len() < 4 {
			continue;
		}
		let status = String::from_utf8_lossy(&part[..2]).into_owned();
		let path = String::from_utf8_lossy(&part[3..]).into_owned();
		let status_bytes = status.as_bytes();
		let is_rename_or_copy = status_bytes
			.first()
			.is_some_and(|&c| c == b'R' || c == b'C')
			|| status_bytes.get(1).is_some_and(|&c| c == b'R' || c == b'C');
		entries.push((status.clone(), path));
		if is_rename_or_copy
			&& let Some(orig_raw) = parts.next()
			&& !orig_raw.is_empty()
		{
			let orig = String::from_utf8_lossy(orig_raw).into_owned();
			entries.push((format!("{status}:orig"), orig));
		}
	}
	entries.sort();
	entries
}

pub fn capture_workspace_snapshot(
	active_root: &Path,
	tracker: &VerificationTracker,
	toolchain: &str,
) -> WorkspaceVerifySnapshot {
	let canonical_root = active_root
		.canonicalize_plain()
		.unwrap_or_else(|_| active_root.to_path_buf());
	let generation = tracker.current_generation();

	let mut hasher = Sha256::new();
	hasher.update_field(b"loop-verify-fingerprint-v1");
	hasher.update_field(canonical_root.to_string_lossy().as_bytes());

	let (revision, git_root, git_common_dir) = if let Some(toplevel_raw) =
		run_git_trimmed(&canonical_root, &["rev-parse", "--show-toplevel"])
	{
		let top = PathBuf::from(&toplevel_raw);
		let top = top.canonicalize_plain().unwrap_or(top);

		let common_dir = run_git_trimmed(&canonical_root, &["rev-parse", "--git-common-dir"])
			.map(|raw| {
				let p = PathBuf::from(&raw);
				let joined = if p.is_absolute() {
					p
				} else {
					canonical_root.join(p)
				};
				joined.canonicalize_plain().unwrap_or(joined)
			});

		let rev = match run_git_trimmed(&top, &["rev-parse", "--verify", "HEAD"]) {
			Some(sha) if !sha.is_empty() => RevisionIdentity::GitHead(sha),
			_ => RevisionIdentity::GitUnborn,
		};

		hasher.update_field(b"git_status");
		if let Some(porcelain_bytes) = run_git_bytes(
			&top,
			&["status", "--porcelain=v1", "-z", "--untracked-files=all"],
		) {
			for (status, repo_rel) in parse_porcelain_z(&porcelain_bytes) {
				hasher.update_field(status.as_bytes());
				hasher.update_field(repo_rel.as_bytes());
				hash_file_state(&mut hasher, &top.join(&repo_rel));
			}
		} else {
			hasher.update_field(b"git_status_unavailable");
		}

		(rev, Some(top), common_dir)
	} else {
		let dot_git = canonical_root.join(".git");
		let fallback_common = dot_git.is_dir().then_some(dot_git);
		hasher.update_field(b"non_git_workspace");
		(RevisionIdentity::NonGitFallback, None, fallback_common)
	};

	hasher.update_field(b"workspace_tree");
	hash_workspace_tree_recursive(&canonical_root, &canonical_root, &mut hasher);
	hash_ancestor_cargo_configs(&canonical_root, git_root.as_deref(), &mut hasher);

	for env_key in ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTDOCFLAGS"] {
		hasher.update_field(env_key.as_bytes());
		match env::var(env_key) {
			Ok(val) => hasher.update_field(val.as_bytes()),
			Err(_) => hasher.update_field(b"<unset>"),
		}
	}

	let content_fingerprint = format!("sha256:{}", hasher.finalize_hex());

	WorkspaceVerifySnapshot {
		workspace_root: canonical_root,
		git_common_dir,
		revision,
		content_fingerprint,
		generation,
		toolchain: toolchain.to_string(),
	}
}
