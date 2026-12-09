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
