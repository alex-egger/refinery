//! Revision-bound verification manifests, content/dirty fingerprinting, bounded in-memory +
//! persistent caching (`<git-common-dir>/loop/verify_cache.json`), and per-key async coalescing.
//!
//! Submodules:
//! - [`hash`]: Pure-Rust streaming SHA-256 and the file/workspace-tree hashing helpers.
//! - [`snapshot`]: Git revision identity and workspace content/dirty fingerprinting.
//! - [`cache`]: Bounded memory + persistent cache and per-key async coalescing gates.

mod cache;
mod hash;
mod snapshot;
#[cfg(test)]
mod tests;

pub(crate) use cache::{GLOBAL_VERIFY_SCHEDULER, VerifyScheduler, now_unix_ms};
pub(crate) use hash::Sha256;
pub(crate) use snapshot::capture_workspace_snapshot;

use std::{
	env,
	path::PathBuf,
	process::{Command, Stdio},
	sync::LazyLock,
};

use serde::{Deserialize, Serialize};

pub const VERIFY_CACHE_SCHEMA_VERSION: u32 = 1;
pub const DISABLE_VERIFY_CACHE_ENV: &str = "LOOP_DISABLE_VERIFY_CACHE";
pub const TOGGLE_VERIFY_CACHE_ENV: &str = "LOOP_CARGO_VERIFY_CACHE";

// ── Manifest & Cache Key Types ───────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum RevisionIdentity {
	GitHead(String),
	GitUnborn,
	NonGitFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifySuiteKind {
	FullVerify,
	TargetedVerify,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VerifyCommandParams {
	pub auto_fmt: bool,
	pub clippy: bool,
	#[serde(default)]
	pub filter: Option<String>,
	pub all_targets: bool,
	pub nocapture: bool,
	#[serde(default)]
	pub fmt_scope: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VerifyCacheKey {
	pub workspace_root: PathBuf,
	pub revision: RevisionIdentity,
	pub content_fingerprint: String,
	pub verification_generation: u64,
	pub params: VerifyCommandParams,
	pub suite_kind: VerifySuiteKind,
	pub toolchain: String,
}

impl VerifyCacheKey {
	pub fn from_snapshot(
		snapshot: &WorkspaceVerifySnapshot,
		params: &VerifyCommandParams,
		suite_kind: VerifySuiteKind,
	) -> Self {
		Self {
			workspace_root: snapshot.workspace_root.clone(),
			revision: snapshot.revision.clone(),
			content_fingerprint: snapshot.content_fingerprint.clone(),
			verification_generation: snapshot.generation,
			params: params.clone(),
			suite_kind,
			toolchain: snapshot.toolchain.clone(),
		}
	}

	pub(crate) fn is_cacheable(&self) -> bool {
		self.suite_kind == VerifySuiteKind::FullVerify && self.params.filter.is_none()
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyManifest {
	pub schema_version: u32,
	pub key: VerifyCacheKey,
	pub warnings: usize,
	pub passed_tests: usize,
	#[serde(default)]
	pub diagnostic_entries: Vec<String>,
	pub steps: Vec<String>,
	pub recorded_unix_ms: u64,
}

impl VerifyManifest {
	pub fn matches_snapshot(
		&self,
		snapshot: &WorkspaceVerifySnapshot,
		params: &VerifyCommandParams,
	) -> bool {
		self.schema_version == VERIFY_CACHE_SCHEMA_VERSION
			&& self.key.is_cacheable()
			&& self.key.workspace_root == snapshot.workspace_root
			&& self.key.revision == snapshot.revision
			&& self.key.content_fingerprint == snapshot.content_fingerprint
			&& self.key.verification_generation == snapshot.generation
			&& self.key.params == *params
			&& self.key.toolchain == snapshot.toolchain
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceVerifySnapshot {
	pub workspace_root: PathBuf,
	pub git_common_dir: Option<PathBuf>,
	pub revision: RevisionIdentity,
	pub content_fingerprint: String,
	pub generation: u64,
	pub toolchain: String,
}

// ── Env Disable Switch & Toolchain Identity ──────────────────────────────────

pub fn parse_verify_cache_disabled(
	disable_env: Option<&str>,
	toggle_env: Option<&str>,
) -> bool {
	if let Some(raw) = disable_env.map(str::trim)
		&& matches!(
			raw.to_ascii_lowercase().as_str(),
			"1" | "true" | "yes" | "on"
		) {
		return true;
	}
	if let Some(raw) = toggle_env.map(str::trim)
		&& matches!(
			raw.to_ascii_lowercase().as_str(),
			"0" | "false" | "no" | "off" | "disabled"
		) {
		return true;
	}
	false
}

pub fn is_verify_cache_disabled() -> bool {
	let disable_val = env::var(DISABLE_VERIFY_CACHE_ENV).ok();
	let toggle_val = env::var(TOGGLE_VERIFY_CACHE_ENV).ok();
	parse_verify_cache_disabled(disable_val.as_deref(), toggle_val.as_deref())
}

static BASE_RUSTC_IDENTITY: LazyLock<String> = LazyLock::new(|| {
	let rustc_bin = env::var("RUSTC")
		.ok()
		.filter(|s| !s.trim().is_empty())
		.unwrap_or_else(|| "rustc".to_string());
	let mut rustc = Command::new(&rustc_bin);
	// rustc is asked for its version only, and gets the filtered environment like any other
	// child of the tools.
	rustc.env_clear();
	rustc.envs(refinery_base::keys::child_environment());
	let output = rustc
		.arg("-vV")
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.output();
	match output {
		Ok(out) if out.status.success() => {
			let text = String::from_utf8_lossy(&out.stdout);
			let summary: Vec<&str> = text
				.lines()
				.map(str::trim)
				.filter(|l| {
					l.starts_with("rustc ")
						|| l.starts_with("commit-hash:")
						|| l.starts_with("host:")
						|| l.starts_with("release:")
				})
				.collect();
			if summary.is_empty() {
				text.trim().to_string()
			} else {
				summary.join(" | ")
			}
		}
		_ => format!("{rustc_bin}:unavailable"),
	}
});

pub fn active_toolchain_identity() -> String {
	let mut id = BASE_RUSTC_IDENTITY.clone();
	if let Ok(tc) = env::var("RUSTUP_TOOLCHAIN") {
		let trimmed = tc.trim();
		if !trimmed.is_empty() {
			id.push_str(" | rustup:");
			id.push_str(trimmed);
		}
	}
	id
}
