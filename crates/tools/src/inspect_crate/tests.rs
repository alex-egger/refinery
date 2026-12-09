use super::*;
use refinery_base::paths::CanonicalizeExt;
use std::sync::atomic::{AtomicUsize, Ordering};

static RANK_FIXTURE_SEQ: AtomicUsize = AtomicUsize::new(1);

/// Synthetic crate source: 14 loose hits per query sort before the exact
/// declarations by filename, which is the ordering that used to hide them.
fn rank_fixture_entry() -> (CrateEntry, std::path::PathBuf) {
	let root = std::env::temp_dir().join(format!(
		"inspect-crate-rank-{}-{}",
		std::process::id(),
		RANK_FIXTURE_SEQ.fetch_add(1, Ordering::Relaxed)
	));
	let _ = fs::remove_dir_all(&root);
	fs::create_dir_all(root.join("src")).unwrap();

	let loose_a: String = (0..14)
		.map(|i| format!("pub struct CompletionCallVariant{i} {{}}\n"))
		.collect();
	let loose_b: String = (0..14)
		.map(|i| format!("pub struct SecondVariant{i} {{}}\n"))
		.collect();
	fs::write(root.join("src/a_loose.rs"), loose_a).unwrap();
	fs::write(root.join("src/b_loose.rs"), loose_b).unwrap();
	fs::write(
		root.join("src/z_exact.rs"),
		"pub struct CompletionCall {}\npub struct Second {}\n",
	)
	.unwrap();
	fs::write(root.join("src/lib.rs"), "").unwrap();

	let canon = root.canonicalize_plain().unwrap();
	let entry = CrateEntry {
		name: "rank-fixture".to_string(),
		lib_name: None,
		version: "0.0.0".to_string(),
		root_dir: canon.clone(),
		entry_src: canon.join("src/lib.rs"),
		is_workspace_member: false,
	};
	(entry, root)
}

#[test]
fn exact_symbol_declaration_outranks_earlier_substring_hits() {
	let (entry, root) = rank_fixture_entry();
	let out = search_crate_symbols(&entry, "CompletionCall", None).unwrap();

	assert!(out.contains("(15 symbol match(es))"), "{out}");
	let exact = out.find("pub struct CompletionCall {}").unwrap();
	let loose = out.find("pub struct CompletionCallVariant0 {}").unwrap();
	assert!(exact < loose, "exact match must precede loose hits: {out}");
	assert!(out.contains("[+3 more matches omitted"), "{out}");

	let _ = fs::remove_dir_all(&root);
}

#[test]
fn multi_query_symbol_search_is_ranked_and_fair() {
	let (entry, root) = rank_fixture_entry();
	let out = search_crate_symbols(&entry, "CompletionCall, Second", None).unwrap();

	let call = out.find("pub struct CompletionCall {}").unwrap();
	let second = out.find("pub struct Second {}").unwrap();
	let loose_call = out.find("pub struct CompletionCallVariant0 {}").unwrap();
	let loose_second = out.find("pub struct SecondVariant0 {}").unwrap();
	assert!(call < loose_call && second < loose_call, "{out}");
	// Round-robin within the loose tier: the second query still gets slots
	// even though the first query alone could fill the 12-block budget.
	assert!(loose_call < loose_second, "{out}");
	assert!(
		!out.contains("pub struct CompletionCallVariant5 {}"),
		"{out}"
	);
	assert!(out.contains("pub struct SecondVariant4 {}"), "{out}");
	assert!(!out.contains("pub struct SecondVariant5 {}"), "{out}");

	let _ = fs::remove_dir_all(&root);
}

#[test]
fn lists_dependencies_follows_reexports_and_enforces_sandbox() {
	let list = inspect_crate_sync(InspectCrateArgs::default()).unwrap();
	assert!(list.contains("cargo crates"));

	let usage = inspect_crate_sync(InspectCrateArgs {
		crate_name: Some("rig".to_string()),
		symbol: Some("Usage, CompletionCall".to_string()),
		..Default::default()
	})
	.unwrap();
	assert!(usage.contains("pub struct Usage"));
	assert!(usage.contains("pub struct CompletionCall"));

	let escape = inspect_crate_sync(InspectCrateArgs {
		crate_name: Some("rig".to_string()),
		file: Some("../../etc/passwd".to_string()),
		..Default::default()
	});
	assert!(escape.is_err());
}
