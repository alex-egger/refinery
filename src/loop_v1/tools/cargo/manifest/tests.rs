//! Tests for the SHA-256 hasher, cache keys, workspace fingerprints, the persistent cache,
//! and the env disable switch.

use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::loop_v1::tools::workspace::VerificationTracker;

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
	let base =
		VerifyCacheKey::from_snapshot(&base_snap, &base_params, VerifySuiteKind::FullVerify);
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
