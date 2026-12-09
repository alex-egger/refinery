use super::*;

#[test]
fn scoped_fmt_collector_only_returns_owned_rust_files() {
	let unique = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.unwrap()
		.as_nanos();
	let tmp = std::env::temp_dir().join(format!("loop-scoped-fmt-{unique}"));
	std::fs::create_dir_all(tmp.join("src/owned")).unwrap();
	std::fs::create_dir_all(tmp.join("src/other")).unwrap();
	std::fs::write(tmp.join("src/owned/a.rs"), "pub fn a() {}\n").unwrap();
	std::fs::write(tmp.join("src/owned/notes.md"), "# notes\n").unwrap();
	std::fs::write(tmp.join("src/other/b.rs"), "pub fn b() {}\n").unwrap();
	let canon = tmp.canonicalize_plain().unwrap();

	let scope = crate::workspace::TaskScope::try_for_workspace(
		&canon,
		["src/owned"],
		Vec::<String>::new(),
	)
	.unwrap();
	let mut files = Vec::new();
	collect_scoped_rust_files(&canon, &canon, &scope, &mut files);
	assert_eq!(files, vec!["src/owned/a.rs".to_string()]);

	let docs_only = crate::workspace::TaskScope::try_for_workspace(
		&canon,
		["src/owned/notes.md"],
		Vec::<String>::new(),
	)
	.unwrap();
	let mut docs_files = Vec::new();
	collect_scoped_rust_files(&canon, &canon, &docs_only, &mut docs_files);
	assert!(docs_files.is_empty());

	let _ = std::fs::remove_dir_all(&canon);
}
