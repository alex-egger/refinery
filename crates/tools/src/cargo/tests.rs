use crate::workspace::cargo_lock_for_target_dir;
use refinery_base::paths::CanonicalizeExt;
use std::sync::atomic::{AtomicUsize, Ordering};

static CARGO_TEST_SEQ: AtomicUsize = AtomicUsize::new(1);

pub(crate) fn create_temp_workspace(prefix: &str) -> std::path::PathBuf {
	let seq = CARGO_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
	let dir = std::env::temp_dir().join(format!(
		"loop_cargo_verify_{prefix}_{}_{seq}",
		std::process::id()
	));
	std::fs::create_dir_all(dir.join("src")).unwrap();
	std::fs::create_dir_all(dir.join("crates/base")).unwrap();
	std::fs::write(dir.join("crates/base/build.rs"), "fn main() {}\n").unwrap();
	std::fs::write(
		dir.join("Cargo.toml"),
		"[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("src/lib.rs"),
		"pub fn answer() -> i32 {\n\t42\n}\n",
	)
	.unwrap();
	dir.canonicalize_plain().unwrap()
}

#[tokio::test]
async fn independent_target_locks_allow_parallel_progress_while_same_target_serializes() {
	let base = create_temp_workspace("target_locks");
	let target_1 = base.join("t1");
	let target_2 = base.join("t2");

	let lock_1a = cargo_lock_for_target_dir(&target_1);
	let lock_1b = cargo_lock_for_target_dir(&target_1);
	let lock_2 = cargo_lock_for_target_dir(&target_2);

	let guard_1 = lock_1a.lock_owned().await;
	assert!(
		lock_1b.try_lock().is_err(),
		"same target dir lock must serialize concurrent callers"
	);
	let guard_2 = lock_2
		.try_lock_owned()
		.expect("distinct target dir lock must not contend with target_1");
	drop(guard_2);
	drop(guard_1);
	assert!(lock_1b.try_lock().is_ok());

	let _ = std::fs::remove_dir_all(&base);
}
