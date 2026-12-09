use super::*;

#[test]
fn read_file_batch_is_deduped_ordered_and_capped_with_hint() {
	let files = (0..15).map(|n| format!("src/f{n}.rs")).collect::<Vec<_>>();
	let args = ReadFileArgs {
		file: Some("src/f0.rs".to_string()),
		files: Some(files.clone()),
		..Default::default()
	};
	let (targets, requested) = collect_read_targets(&args).unwrap();
	assert_eq!(requested, 15); // f0 appears in both `file` and `files`
	assert_eq!(targets.len(), MAX_READ_FILES);
	assert_eq!(targets[0], "src/f0.rs");
	assert_eq!(targets[1], "src/f1.rs");
	assert_eq!(targets.last().unwrap(), "src/f11.rs");
	let hint = read_files_truncation_hint(requested);
	assert!(hint.contains(&format!("truncated at {MAX_READ_FILES} files")));
	assert!(hint.contains("15 requested"));

	let small = ReadFileArgs {
		files: Some(vec![
			"src/b.rs".into(),
			" src/a.rs ".into(),
			"src/b.rs".into(),
		]),
		..Default::default()
	};
	let (kept, requested) = collect_read_targets(&small).unwrap();
	assert_eq!(kept, vec!["src/b.rs", "src/a.rs"]);
	assert_eq!(requested, 2);
	assert!(read_files_truncation_hint(requested).is_empty());
}

#[tokio::test]
async fn read_file_batch_headers_include_each_files_full_content_revision() {
	use crate::workspace::{WORKSPACE_ROOT, content_revision};
	use rig::tool::{Tool, ToolContext};
	use std::{
		fs,
		sync::atomic::{AtomicUsize, Ordering},
	};

	static NEXT_SANDBOX: AtomicUsize = AtomicUsize::new(1);
	let id = NEXT_SANDBOX.fetch_add(1, Ordering::Relaxed);
	let rel_dir = format!("target/tool_test_rev_read_{}_{}", std::process::id(), id);
	let abs_dir = WORKSPACE_ROOT.join(&rel_dir);
	fs::create_dir_all(&abs_dir).unwrap();

	let text_a = "alpha\nbeta\ngamma\n";
	let text_b = "one\ntwo\n";
	fs::write(abs_dir.join("a.txt"), text_a).unwrap();
	fs::write(abs_dir.join("b.txt"), text_b).unwrap();

	let args: ReadFileArgs = serde_json::from_value(json!({
		"files": [format!("{rel_dir}/a.txt"), format!("{rel_dir}/b.txt")],
		"ranges": "1-1"
	}))
	.unwrap();
	let mut ctx = ToolContext::default();
	let out = ReadFile.call(&mut ctx, args).await.unwrap();
	assert!(out.contains(&format!("rev={}", content_revision(text_a))));
	assert!(out.contains(&format!("rev={}", content_revision(text_b))));
	assert!(out.contains("lines 1 of 3"));
	assert!(out.contains("lines 1 of 2"));

	fs::remove_dir_all(&abs_dir).unwrap();
}
