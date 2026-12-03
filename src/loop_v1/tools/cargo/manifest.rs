//! Revision-bound verification manifests, content/dirty fingerprinting, bounded in-memory +
//! persistent caching (`<git-common-dir>/loop/verify_cache.json`), and per-key async coalescing.

use std::{
	collections::{HashMap, VecDeque},
	env,
	fs::{self, File, OpenOptions},
	io::{Read, Seek, SeekFrom, Write},
	path::{Path, PathBuf},
	process::{Command, Stdio},
	sync::{
		Arc, LazyLock, Mutex,
		atomic::{AtomicU64, Ordering},
	},
	time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::loop_v1::paths::CanonicalizeExt;
use crate::loop_v1::tools::workspace::{IGNORED_DIRS, VerificationTracker};

pub(crate) const VERIFY_CACHE_SCHEMA_VERSION: u32 = 1;
pub(crate) const DISABLE_VERIFY_CACHE_ENV: &str = "LOOP_DISABLE_VERIFY_CACHE";
pub(crate) const TOGGLE_VERIFY_CACHE_ENV: &str = "LOOP_CARGO_VERIFY_CACHE";

const PERSISTENT_CACHE_REL_DIR: &str = "loop";
const PERSISTENT_CACHE_FILE_NAME: &str = "verify_cache.json";
const DEFAULT_MAX_MEMORY_ENTRIES: usize = 64;
const DEFAULT_MAX_PERSISTENT_ENTRIES: usize = 32;
const MAX_PERSISTENT_CACHE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_INFLIGHT_GATES: usize = 128;
const MAX_HASHED_FILE_BYTES: u64 = 32 * 1024 * 1024;
const LARGE_FILE_SAMPLE_BYTES: usize = 64 * 1024;

static PERSIST_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

// ── Pure-Rust Streaming SHA-256 (FIPS 180-4) ─────────────────────────────────

const SHA256_INIT: [u32; 8] = [
	0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
	0x5be0cd19,
];

const SHA256_K: [u32; 64] = [
	0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
	0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
	0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
	0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
	0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
	0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
	0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
	0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
	0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
	0xc67178f2,
];

#[derive(Clone)]
pub(crate) struct Sha256 {
	state: [u32; 8],
	buf: [u8; 64],
	buf_len: usize,
	total_bytes: u64,
}

impl Default for Sha256 {
	fn default() -> Self {
		Self::new()
	}
}

impl Sha256 {
	pub(crate) fn new() -> Self {
		Self {
			state: SHA256_INIT,
			buf: [0u8; 64],
			buf_len: 0,
			total_bytes: 0,
		}
	}

	pub(crate) fn update(&mut self, mut data: &[u8]) {
		self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
		if self.buf_len > 0 {
			let needed = 64 - self.buf_len;
			if data.len() < needed {
				self.buf[self.buf_len..self.buf_len + data.len()].copy_from_slice(data);
				self.buf_len += data.len();
				return;
			}
			self.buf[self.buf_len..64].copy_from_slice(&data[..needed]);
			let block = self.buf;
			self.compress_block(&block);
			self.buf_len = 0;
			data = &data[needed..];
		}

		while data.len() >= 64 {
			let mut block = [0u8; 64];
			block.copy_from_slice(&data[..64]);
			self.compress_block(&block);
			data = &data[64..];
		}

		if !data.is_empty() {
			self.buf[..data.len()].copy_from_slice(data);
			self.buf_len = data.len();
		}
	}

	pub(crate) fn update_field(&mut self, bytes: &[u8]) {
		self.update(&(bytes.len() as u64).to_le_bytes());
		self.update(bytes);
	}

	pub(crate) fn finalize_hex(mut self) -> String {
		let bit_len = self.total_bytes.wrapping_mul(8);
		self.buf[self.buf_len] = 0x80;
		self.buf_len += 1;

		if self.buf_len > 56 {
			self.buf[self.buf_len..64].fill(0);
			let block = self.buf;
			self.compress_block(&block);
			self.buf_len = 0;
		}

		self.buf[self.buf_len..56].fill(0);
		self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
		let final_block = self.buf;
		self.compress_block(&final_block);

		const HEX: &[u8; 16] = b"0123456789abcdef";
		let mut out = String::with_capacity(64);
		for word in self.state {
			for b in word.to_be_bytes() {
				out.push(HEX[(b >> 4) as usize] as char);
				out.push(HEX[(b & 0x0f) as usize] as char);
			}
		}
		out
	}

	fn compress_block(&mut self, block: &[u8; 64]) {
		let mut w = [0u32; 64];
		for (i, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
			w[i] = u32::from_be_bytes(*chunk);
		}
		for i in 16..64 {
			let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
			let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
			w[i] = w[i - 16]
				.wrapping_add(s0)
				.wrapping_add(w[i - 7])
				.wrapping_add(s1);
		}

		let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
		for i in 0..64 {
			let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
			let ch = (e & f) ^ ((!e) & g);
			let temp1 = h
				.wrapping_add(s1)
				.wrapping_add(ch)
				.wrapping_add(SHA256_K[i])
				.wrapping_add(w[i]);
			let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
			let maj = (a & b) ^ (a & c) ^ (b & c);
			let temp2 = s0.wrapping_add(maj);

			h = g;
			g = f;
			f = e;
			e = d.wrapping_add(temp1);
			d = c;
			c = b;
			b = a;
			a = temp1.wrapping_add(temp2);
		}

		self.state[0] = self.state[0].wrapping_add(a);
		self.state[1] = self.state[1].wrapping_add(b);
		self.state[2] = self.state[2].wrapping_add(c);
		self.state[3] = self.state[3].wrapping_add(d);
		self.state[4] = self.state[4].wrapping_add(e);
		self.state[5] = self.state[5].wrapping_add(f);
		self.state[6] = self.state[6].wrapping_add(g);
		self.state[7] = self.state[7].wrapping_add(h);
	}
}

// ── Manifest & Cache Key Types ───────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum RevisionIdentity {
	GitHead(String),
	GitUnborn,
	NonGitFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum VerifySuiteKind {
	FullVerify,
	TargetedVerify,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct VerifyCommandParams {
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
pub(crate) struct VerifyCacheKey {
	pub workspace_root: PathBuf,
	pub revision: RevisionIdentity,
	pub content_fingerprint: String,
	pub verification_generation: u64,
	pub params: VerifyCommandParams,
	pub suite_kind: VerifySuiteKind,
	pub toolchain: String,
}

impl VerifyCacheKey {
	pub(crate) fn from_snapshot(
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
pub(crate) struct VerifyManifest {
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
	pub(crate) fn matches_snapshot(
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
pub(crate) struct WorkspaceVerifySnapshot {
	pub workspace_root: PathBuf,
	pub git_common_dir: Option<PathBuf>,
	pub revision: RevisionIdentity,
	pub content_fingerprint: String,
	pub generation: u64,
	pub toolchain: String,
}

// ── Env Disable Switch & Toolchain Identity ──────────────────────────────────

pub(crate) fn parse_verify_cache_disabled(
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

pub(crate) fn is_verify_cache_disabled() -> bool {
	let disable_val = env::var(DISABLE_VERIFY_CACHE_ENV).ok();
	let toggle_val = env::var(TOGGLE_VERIFY_CACHE_ENV).ok();
	parse_verify_cache_disabled(disable_val.as_deref(), toggle_val.as_deref())
}

static BASE_RUSTC_IDENTITY: LazyLock<String> = LazyLock::new(|| {
	let rustc_bin = env::var("RUSTC")
		.ok()
		.filter(|s| !s.trim().is_empty())
		.unwrap_or_else(|| "rustc".to_string());
	let output = Command::new(&rustc_bin)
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

pub(crate) fn active_toolchain_identity() -> String {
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

// ── Git + Workspace Content/Dirty Fingerprinting ─────────────────────────────

fn run_git_bytes(cwd: &Path, args: &[&str]) -> Option<Vec<u8>> {
	let out = Command::new("git")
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

fn hash_file_state(hasher: &mut Sha256, path: &Path) {
	let Ok(meta) = fs::symlink_metadata(path) else {
		hasher.update_field(b"missing");
		return;
	};
	let ft = meta.file_type();
	if ft.is_symlink() {
		hasher.update_field(b"symlink");
		match fs::read_link(path) {
			Ok(target) => hasher.update_field(target.to_string_lossy().as_bytes()),
			Err(_) => hasher.update_field(b"unreadable_link"),
		}
		return;
	}
	if !ft.is_file() {
		hasher.update_field(b"non_regular");
		return;
	}

	let len = meta.len();
	hasher.update_field(b"file");
	hasher.update(&len.to_le_bytes());

	let Ok(mut file) = File::open(path) else {
		hasher.update_field(b"unreadable_file");
		return;
	};

	if len <= MAX_HASHED_FILE_BYTES {
		let mut file_hasher = Sha256::new();
		let mut buf = [0u8; 64 * 1024];
		loop {
			match file.read(&mut buf) {
				Ok(0) => break,
				Ok(n) => file_hasher.update(&buf[..n]),
				Err(_) => {
					hasher.update_field(b"read_err");
					return;
				}
			}
		}
		let hex = file_hasher.finalize_hex();
		hasher.update_field(hex.as_bytes());
	} else {
		let mtime_ns = meta
			.modified()
			.ok()
			.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
			.map(|d| d.as_nanos() as u64)
			.unwrap_or(0);
		hasher.update(&mtime_ns.to_le_bytes());
		let mut sample = vec![0u8; LARGE_FILE_SAMPLE_BYTES];
		if let Ok(n) = file.read(&mut sample) {
			hasher.update_field(&sample[..n]);
		}
		if file
			.seek(SeekFrom::End(-(LARGE_FILE_SAMPLE_BYTES as i64)))
			.is_ok()
			&& let Ok(n) = file.read(&mut sample)
		{
			hasher.update_field(&sample[..n]);
		}
	}
}

fn hash_workspace_tree_recursive(root: &Path, current: &Path, hasher: &mut Sha256) {
	let Ok(read_dir) = fs::read_dir(current) else {
		return;
	};
	let mut entries: Vec<_> = read_dir.flatten().collect();
	entries.sort_by_key(|e| e.file_name());

	for entry in entries {
		let fname = entry.file_name();
		let fname_str = fname.to_string_lossy();
		if fname_str.contains(".loop-tmp-") || fname_str.starts_with(".verify_cache.json.tmp-")
		{
			continue;
		}
		let path = entry.path();
		let Ok(rel_raw) = path.strip_prefix(root) else {
			continue;
		};
		let rel = rel_raw.to_string_lossy().replace('\\', "/");
		let Ok(meta) = fs::symlink_metadata(&path) else {
			continue;
		};
		let ft = meta.file_type();
		if ft.is_dir() {
			if IGNORED_DIRS.contains(&fname_str.as_ref()) {
				continue;
			}
			hasher.update_field(b"dir");
			hasher.update_field(rel.as_bytes());
			hash_workspace_tree_recursive(root, &path, hasher);
		} else {
			hasher.update_field(b"entry");
			hasher.update_field(rel.as_bytes());
			hash_file_state(hasher, &path);
		}
	}
}

fn hash_ancestor_cargo_configs(
	canonical_root: &Path,
	stop_at: Option<&Path>,
	hasher: &mut Sha256,
) {
	const ANCESTOR_BUILD_FILES: &[&str] = &[
		"Cargo.toml",
		"Cargo.lock",
		"rust-toolchain",
		"rust-toolchain.toml",
		".cargo/config.toml",
		".cargo/config",
	];
	for (depth, ancestor) in canonical_root.ancestors().skip(1).enumerate() {
		for rel in ANCESTOR_BUILD_FILES {
			let candidate = ancestor.join(rel);
			if candidate.exists() {
				hasher.update_field(b"ancestor_cfg");
				hasher.update(&(depth as u64).to_le_bytes());
				hasher.update_field(rel.as_bytes());
				hash_file_state(hasher, &candidate);
			}
		}
		if stop_at.is_some_and(|stop| ancestor == stop) {
			break;
		}
	}
}

pub(crate) fn capture_workspace_snapshot(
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

// ── Bounded In-Memory + Persistent Cache & Per-Key Async Coalescing Gate ─────

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PersistentVerifyCacheFile {
	version: u32,
	#[serde(default)]
	entries: Vec<VerifyManifest>,
}

pub(crate) struct VerifyScheduler {
	memory: Mutex<VecDeque<VerifyManifest>>,
	persist_lock: Mutex<()>,
	inflight: Mutex<HashMap<VerifyCacheKey, Arc<tokio::sync::Mutex<()>>>>,
	max_memory_entries: usize,
	max_persistent_entries: usize,
	persistent_path_override: Option<PathBuf>,
}

impl Default for VerifyScheduler {
	fn default() -> Self {
		Self::new()
	}
}

impl VerifyScheduler {
	pub(crate) fn new() -> Self {
		Self {
			memory: Mutex::new(VecDeque::new()),
			persist_lock: Mutex::new(()),
			inflight: Mutex::new(HashMap::new()),
			max_memory_entries: DEFAULT_MAX_MEMORY_ENTRIES,
			max_persistent_entries: DEFAULT_MAX_PERSISTENT_ENTRIES,
			persistent_path_override: None,
		}
	}

	#[cfg(test)]
	pub(crate) fn with_limits_and_path(
		max_memory_entries: usize,
		max_persistent_entries: usize,
		persistent_path: Option<PathBuf>,
	) -> Self {
		Self {
			memory: Mutex::new(VecDeque::new()),
			persist_lock: Mutex::new(()),
			inflight: Mutex::new(HashMap::new()),
			max_memory_entries: max_memory_entries.max(1),
			max_persistent_entries: max_persistent_entries.max(1),
			persistent_path_override: persistent_path,
		}
	}

	#[cfg(test)]
	pub(crate) fn clear_memory(&self) {
		let mut guard = self.memory.lock().unwrap_or_else(|e| e.into_inner());
		guard.clear();
	}

	#[cfg(test)]
	pub(crate) fn memory_len(&self) -> usize {
		let guard = self.memory.lock().unwrap_or_else(|e| e.into_inner());
		guard.len()
	}

	/// Return the per-key async coalescing gate for `key`.
	pub(crate) fn gate_for(&self, key: &VerifyCacheKey) -> Arc<tokio::sync::Mutex<()>> {
		let mut guard = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
		if let Some(existing) = guard.get(key) {
			return Arc::clone(existing);
		}
		if guard.len() >= MAX_INFLIGHT_GATES {
			guard.retain(|_, mutex| Arc::strong_count(mutex) > 1);
		}
		let gate = Arc::new(tokio::sync::Mutex::new(()));
		guard.insert(key.clone(), Arc::clone(&gate));
		gate
	}

	pub(crate) fn persistent_cache_path(
		&self,
		snapshot: &WorkspaceVerifySnapshot,
	) -> Option<PathBuf> {
		if let Some(custom) = &self.persistent_path_override {
			return Some(custom.clone());
		}
		let git_dir = snapshot.git_common_dir.as_ref()?;
		Some(
			git_dir
				.join(PERSISTENT_CACHE_REL_DIR)
				.join(PERSISTENT_CACHE_FILE_NAME),
		)
	}

	/// Lookup a cached manifest matching `key` from memory first, then persistent storage.
	pub(crate) fn lookup(
		&self,
		key: &VerifyCacheKey,
		snapshot: &WorkspaceVerifySnapshot,
	) -> Option<VerifyManifest> {
		if !key.is_cacheable() {
			return None;
		}
		{
			let mut mem = self.memory.lock().unwrap_or_else(|e| e.into_inner());
			if let Some(idx) = mem.iter().position(|m| &m.key == key) {
				let found = mem.remove(idx)?;
				if found.schema_version == VERIFY_CACHE_SCHEMA_VERSION
					&& found.key.is_cacheable()
				{
					mem.push_back(found.clone());
					return Some(found);
				}
			}
		}

		let disk_path = self.persistent_cache_path(snapshot)?;
		let loaded = {
			let _guard = self.persist_lock.lock().unwrap_or_else(|e| e.into_inner());
			load_persistent_entries(&disk_path)
		};
		let found = loaded.into_iter().rfind(|m| &m.key == key)?;
		self.insert_memory_only(found.clone());
		Some(found)
	}

	fn insert_memory_only(&self, manifest: VerifyManifest) {
		if !manifest.key.is_cacheable()
			|| manifest.schema_version != VERIFY_CACHE_SCHEMA_VERSION
		{
			return;
		}
		let mut mem = self.memory.lock().unwrap_or_else(|e| e.into_inner());
		mem.retain(|m| m.key != manifest.key);
		while mem.len() >= self.max_memory_entries {
			mem.pop_front();
		}
		mem.push_back(manifest);
	}

	/// Record a successful full-suite `VerifyManifest` into memory and persistent storage.
	pub(crate) fn store(&self, manifest: VerifyManifest, snapshot: &WorkspaceVerifySnapshot) {
		if !manifest.key.is_cacheable()
			|| manifest.schema_version != VERIFY_CACHE_SCHEMA_VERSION
		{
			return;
		}
		self.insert_memory_only(manifest.clone());

		if let Some(disk_path) = self.persistent_cache_path(snapshot) {
			let _guard = self.persist_lock.lock().unwrap_or_else(|e| e.into_inner());
			let _ = store_persistent_entry(&disk_path, manifest, self.max_persistent_entries);
		}
	}
}

pub(crate) fn now_unix_ms() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|d| d.as_millis() as u64)
		.unwrap_or(0)
}

/// Load valid entries from `path`, tolerating missing, oversized, non-regular, or corrupt files.
fn load_persistent_entries(path: &Path) -> Vec<VerifyManifest> {
	let Ok(meta) = fs::symlink_metadata(path) else {
		return Vec::new();
	};
	if !meta.file_type().is_file() || meta.len() > MAX_PERSISTENT_CACHE_BYTES {
		return Vec::new();
	}
	let Ok(bytes) = fs::read(path) else {
		return Vec::new();
	};
	if bytes.len() as u64 > MAX_PERSISTENT_CACHE_BYTES {
		return Vec::new();
	}
	let Ok(parsed) = serde_json::from_slice::<PersistentVerifyCacheFile>(&bytes) else {
		return Vec::new();
	};
	if parsed.version != VERIFY_CACHE_SCHEMA_VERSION {
		return Vec::new();
	}
	parsed
		.entries
		.into_iter()
		.filter(|m| m.schema_version == VERIFY_CACHE_SCHEMA_VERSION && m.key.is_cacheable())
		.collect()
}

/// Atomically persist `manifest` into `path` via sibling temp file + `sync_all` + `rename`.
fn store_persistent_entry(
	path: &Path,
	manifest: VerifyManifest,
	max_entries: usize,
) -> std::io::Result<()> {
	if let Ok(meta) = fs::symlink_metadata(path)
		&& !meta.file_type().is_file()
	{
		return Ok(());
	}
	let Some(parent) = path.parent() else {
		return Ok(());
	};
	fs::create_dir_all(parent)?;

	let mut entries = load_persistent_entries(path);
	entries.retain(|m| m.key != manifest.key);
	entries.push(manifest);
	if entries.len() > max_entries {
		let drop_count = entries.len() - max_entries;
		entries.drain(..drop_count);
	}

	let envelope = PersistentVerifyCacheFile {
		version: VERIFY_CACHE_SCHEMA_VERSION,
		entries,
	};
	let payload = serde_json::to_vec_pretty(&envelope).map_err(std::io::Error::other)?;

	let seq = PERSIST_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
	let base_name = path
		.file_name()
		.and_then(|n| n.to_str())
		.unwrap_or(PERSISTENT_CACHE_FILE_NAME);
	let tmp_path = parent.join(format!(".{base_name}.tmp-{}-{seq}", std::process::id()));

	let write_res = (|| -> std::io::Result<()> {
		let mut file = OpenOptions::new()
			.write(true)
			.create_new(true)
			.open(&tmp_path)?;
		file.write_all(&payload)?;
		file.flush()?;
		let _ = file.sync_all();
		drop(file);
		fs::rename(&tmp_path, path)
	})();

	if let Err(e) = write_res {
		let _ = fs::remove_file(&tmp_path);
		return Err(e);
	}
	Ok(())
}

pub(crate) static GLOBAL_VERIFY_SCHEDULER: LazyLock<VerifyScheduler> =
	LazyLock::new(VerifyScheduler::new);

#[cfg(test)]
mod tests {
	use super::*;

	static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);

	fn temp_test_dir(prefix: &str) -> PathBuf {
		let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
		let dir = env::temp_dir().join(format!(
			"loop_manifest_{prefix}_{}_{seq}",
			std::process::id()
		));
		fs::create_dir_all(&dir).unwrap();
		dir
	}

	fn sample_params() -> VerifyCommandParams {
		VerifyCommandParams {
			auto_fmt: true,
			clippy: false,
			filter: None,
			all_targets: true,
			nocapture: false,
			fmt_scope: None,
		}
	}

	#[test]
	fn sha256_matches_nist_fips_vectors() {
		let empty = Sha256::new().finalize_hex();
		assert_eq!(
			empty,
			"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
		);

		let mut abc = Sha256::new();
		abc.update(b"abc");
		assert_eq!(
			abc.finalize_hex(),
			"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
		);

		let mut multi = Sha256::new();
		multi.update(b"abcdbcdecdefdefgefghfghighijhijk");
		multi.update(b"ijkljklmklmnlmnomnopnopq");
		assert_eq!(
			multi.finalize_hex(),
			"248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
		);
	}

	#[test]
	fn verify_cache_key_distinguishes_every_dimension_and_rejects_filtered_caching() {
		let base_snap = WorkspaceVerifySnapshot {
			workspace_root: PathBuf::from("/ws/a"),
			git_common_dir: Some(PathBuf::from("/ws/a/.git")),
			revision: RevisionIdentity::GitHead("1111111".to_string()),
			content_fingerprint: "sha256:aaa".to_string(),
			generation: 1,
			toolchain: "rustc 1.88.0".to_string(),
		};
		let base_params = sample_params();
		let base = VerifyCacheKey::from_snapshot(
			&base_snap,
			&base_params,
			VerifySuiteKind::FullVerify,
		);
		assert!(base.is_cacheable());

		// 1. Workspace root / worktree difference
		let mut diff_root = base.clone();
		diff_root.workspace_root = PathBuf::from("/ws/worktree-b");
		assert_ne!(base, diff_root);

		// 2. Revision / Git HEAD vs non-Git fallback difference
		let mut diff_rev = base.clone();
		diff_rev.revision = RevisionIdentity::GitHead("2222222".to_string());
		assert_ne!(base, diff_rev);
		let mut non_git = base.clone();
		non_git.revision = RevisionIdentity::NonGitFallback;
		assert_ne!(base, non_git);

		// 3. Content/dirty fingerprint difference
		let mut diff_fp = base.clone();
		diff_fp.content_fingerprint = "sha256:bbb".to_string();
		assert_ne!(base, diff_fp);

		// 4. Verification generation difference
		let mut diff_gen = base.clone();
		diff_gen.verification_generation = 2;
		assert_ne!(base, diff_gen);

		// 5. Command parameters (fmt / clippy / filter / all_targets / nocapture / fmt_scope)
		let mut p_fmt = base.clone();
		p_fmt.params.auto_fmt = false;
		assert_ne!(base, p_fmt);

		let mut p_clippy = base.clone();
		p_clippy.params.clippy = true;
		assert_ne!(base, p_clippy);

		let mut p_targets = base.clone();
		p_targets.params.all_targets = false;
		assert_ne!(base, p_targets);

		let mut p_nocapture = base.clone();
		p_nocapture.params.nocapture = true;
		assert_ne!(base, p_nocapture);

		let mut p_scope = base.clone();
		p_scope.params.fmt_scope = Some("scoped:abc".to_string());
		assert_ne!(base, p_scope);

		let mut p_filter = base.clone();
		p_filter.params.filter = Some("smoke".to_string());
		assert_ne!(base, p_filter);
		assert!(!p_filter.is_cacheable());

		// 6. Suite kind difference
		let mut targeted = base.clone();
		targeted.suite_kind = VerifySuiteKind::TargetedVerify;
		assert_ne!(base, targeted);
		assert!(!targeted.is_cacheable());

		// 7. Toolchain difference
		let mut diff_tc = base.clone();
		diff_tc.toolchain = "rustc 1.89.0-nightly".to_string();
		assert_ne!(base, diff_tc);
	}

	#[test]
	fn snapshot_fingerprint_detects_uncommitted_tracked_untracked_and_deleted_edits_in_git_and_nongit()
	 {
		// 1. Non-Git workspace fallback
		let non_git_dir = temp_test_dir("nongit");
		fs::create_dir_all(non_git_dir.join("src")).unwrap();
		fs::write(
			non_git_dir.join("Cargo.toml"),
			"[package]\nname = \"demo\"\n",
		)
		.unwrap();
		fs::write(non_git_dir.join("src/lib.rs"), "pub fn v() -> i32 { 1 }\n").unwrap();

		let tracker = VerificationTracker::new();
		let s1 = capture_workspace_snapshot(&non_git_dir, &tracker, "rustc-test");
		assert_eq!(s1.revision, RevisionIdentity::NonGitFallback);

		// Same-length 1-byte edit must change fingerprint immediately (no mtime race).
		fs::write(non_git_dir.join("src/lib.rs"), "pub fn v() -> i32 { 2 }\n").unwrap();
		let s2 = capture_workspace_snapshot(&non_git_dir, &tracker, "rustc-test");
		assert_ne!(s1.content_fingerprint, s2.content_fingerprint);

		// Ignored `target/` files must NOT pollute workspace fingerprint.
		fs::create_dir_all(non_git_dir.join("target/debug")).unwrap();
		fs::write(non_git_dir.join("target/debug/artifact"), b"bin").unwrap();
		let s2_with_target = capture_workspace_snapshot(&non_git_dir, &tracker, "rustc-test");
		assert_eq!(s2.content_fingerprint, s2_with_target.content_fingerprint);

		// 2. Git repository: HEAD commit, dirty edit, untracked file, deletion, new commit
		let git_dir = temp_test_dir("gitrepo");
		fs::create_dir_all(git_dir.join("src")).unwrap();
		fs::write(git_dir.join("Cargo.toml"), "[package]\nname = \"gdemo\"\n").unwrap();
		fs::write(git_dir.join("src/lib.rs"), "pub fn ok() -> bool { true }\n").unwrap();

		let git_ok = Command::new("git")
			.arg("init")
			.current_dir(&git_dir)
			.output()
			.is_ok_and(|o| o.status.success());
		if git_ok {
			let _ = Command::new("git")
				.args(["add", "."])
				.current_dir(&git_dir)
				.output();
			let committed = Command::new("git")
				.args([
					"-c",
					"user.name=Test",
					"-c",
					"user.email=test@example.com",
					"-c",
					"commit.gpgsign=false",
					"commit",
					"-m",
					"init",
				])
				.current_dir(&git_dir)
				.output()
				.is_ok_and(|o| o.status.success());
			assert!(committed);

			let clean = capture_workspace_snapshot(&git_dir, &tracker, "rustc-test");
			assert!(matches!(clean.revision, RevisionIdentity::GitHead(_)));
			assert!(clean.git_common_dir.is_some());

			// Uncommitted edit to tracked file
			fs::write(
				git_dir.join("src/lib.rs"),
				"pub fn ok() -> bool { false }\n",
			)
			.unwrap();
			let dirty_tracked = capture_workspace_snapshot(&git_dir, &tracker, "rustc-test");
			assert_eq!(clean.revision, dirty_tracked.revision);
			assert_ne!(clean.content_fingerprint, dirty_tracked.content_fingerprint);

			// Revert tracked edit -> matches clean fingerprint again
			fs::write(git_dir.join("src/lib.rs"), "pub fn ok() -> bool { true }\n").unwrap();
			let reverted = capture_workspace_snapshot(&git_dir, &tracker, "rustc-test");
			assert_eq!(clean.content_fingerprint, reverted.content_fingerprint);

			// Untracked file addition
			fs::write(git_dir.join("src/extra.rs"), "pub const X: u8 = 1;\n").unwrap();
			let dirty_untracked = capture_workspace_snapshot(&git_dir, &tracker, "rustc-test");
			assert_ne!(
				clean.content_fingerprint,
				dirty_untracked.content_fingerprint
			);

			// Remove untracked file, commit a new revision -> HEAD changes
			fs::remove_file(git_dir.join("src/extra.rs")).unwrap();
			fs::write(
				git_dir.join("src/lib.rs"),
				"pub fn ok() -> bool { true }\n// v2\n",
			)
			.unwrap();
			let _ = Command::new("git")
				.args(["add", "."])
				.current_dir(&git_dir)
				.output();
			let _ = Command::new("git")
				.args([
					"-c",
					"user.name=Test",
					"-c",
					"user.email=test@example.com",
					"-c",
					"commit.gpgsign=false",
					"commit",
					"-m",
					"v2",
				])
				.current_dir(&git_dir)
				.output();
			let next_head = capture_workspace_snapshot(&git_dir, &tracker, "rustc-test");
			assert_ne!(clean.revision, next_head.revision);
		}

		let _ = fs::remove_dir_all(&non_git_dir);
		let _ = fs::remove_dir_all(&git_dir);
	}

	#[test]
	fn persistent_cache_tolerates_corrupt_files_enforces_bounds_and_recovers_atomically() {
		let dir = temp_test_dir("persist");
		let cache_path = dir.join(".git/loop/verify_cache.json");
		fs::create_dir_all(cache_path.parent().unwrap()).unwrap();

		// 1. Corrupt non-JSON bytes are tolerated without panicking or failing.
		fs::write(&cache_path, b"{not valid json: \xff\xfe").unwrap();

		let scheduler = VerifyScheduler::with_limits_and_path(2, 2, Some(cache_path.clone()));
		let snap_for = |gen_id: u64| WorkspaceVerifySnapshot {
			workspace_root: dir.clone(),
			git_common_dir: Some(dir.join(".git")),
			revision: RevisionIdentity::GitHead("abcdef".to_string()),
			content_fingerprint: format!("sha256:fp-{gen_id}"),
			generation: gen_id,
			toolchain: "rustc-test".to_string(),
		};
		let params = sample_params();

		let s1 = snap_for(1);
		let k1 = VerifyCacheKey::from_snapshot(&s1, &params, VerifySuiteKind::FullVerify);
		assert!(scheduler.lookup(&k1, &s1).is_none());

		// 2. Unsupported schema version is also tolerated cleanly as a cache miss.
		fs::write(&cache_path, r#"{"version": 999, "entries": []}"#).unwrap();
		assert!(scheduler.lookup(&k1, &s1).is_none());

		// 3. Storing 3 entries into a max-2 cache evicts the oldest in both memory and disk,
		//    and atomically replaces the previously corrupt/unsupported file with valid v1 JSON.
		for g in 1..=3 {
			let s = snap_for(g);
			let k = VerifyCacheKey::from_snapshot(&s, &params, VerifySuiteKind::FullVerify);
			let m = VerifyManifest {
				schema_version: VERIFY_CACHE_SCHEMA_VERSION,
				key: k,
				warnings: 0,
				passed_tests: g as usize,
				diagnostic_entries: Vec::new(),
				steps: vec!["test ✓".to_string()],
				recorded_unix_ms: g * 100,
			};
			scheduler.store(m, &s);
		}
		assert_eq!(scheduler.memory_len(), 2);
		assert!(
			scheduler.lookup(&k1, &s1).is_none(),
			"oldest entry g=1 must be evicted"
		);

		// Clear in-memory cache to verify persistent reload of g=2 and g=3 from disk.
		scheduler.clear_memory();
		assert_eq!(scheduler.memory_len(), 0);

		let s2 = snap_for(2);
		let k2 = VerifyCacheKey::from_snapshot(&s2, &params, VerifySuiteKind::FullVerify);
		let s3 = snap_for(3);
		let k3 = VerifyCacheKey::from_snapshot(&s3, &params, VerifySuiteKind::FullVerify);
		assert_eq!(scheduler.lookup(&k2, &s2).unwrap().passed_tests, 2);
		assert_eq!(scheduler.lookup(&k3, &s3).unwrap().passed_tests, 3);

		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn disable_env_switch_parser_recognizes_disable_and_toggle_values() {
		assert!(!parse_verify_cache_disabled(None, None));
		assert!(!parse_verify_cache_disabled(Some("0"), Some("1")));
		assert!(parse_verify_cache_disabled(Some("1"), None));
		assert!(parse_verify_cache_disabled(Some("true"), None));
		assert!(parse_verify_cache_disabled(Some("ON"), None));
		assert!(parse_verify_cache_disabled(None, Some("0")));
		assert!(parse_verify_cache_disabled(None, Some("false")));
		assert!(parse_verify_cache_disabled(None, Some("disabled")));
	}
}
