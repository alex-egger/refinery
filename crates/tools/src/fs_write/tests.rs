use super::*;

#[test]
fn test_append_to_text_outcomes() {
	let res = append_to_text("line 1\n", "line 2", true);
	assert_eq!(res.total_lines, 2);
	assert_eq!(res.new_content, "line 1\nline 2\n");
}

#[test]
fn write_append_and_move_report_content_revisions() {
	use crate::workspace::WORKSPACE_ROOT;
	use std::sync::atomic::{AtomicUsize, Ordering};

	static NEXT_SANDBOX: AtomicUsize = AtomicUsize::new(1);
	let id = NEXT_SANDBOX.fetch_add(1, Ordering::Relaxed);
	let rel_dir = format!("target/tool_test_rev_write_{}_{}", std::process::id(), id);
	let abs_dir = WORKSPACE_ROOT.join(&rel_dir);
	fs::create_dir_all(&abs_dir).unwrap();

	let src = format!("{rel_dir}/src.txt");
	let initial = "one\ntwo\n";
	let wrote = write_file(src.clone(), initial.to_string()).unwrap();
	assert!(
		wrote.contains(&format!("rev={}", content_revision(initial))),
		"{wrote}"
	);

	let appended_content = "one\ntwo\nthree\n";
	let appended = append_file(src.clone(), "three".into(), Some(true), Some(true)).unwrap();
	assert!(
		appended.contains(&format!(
			"rev={}->{}",
			content_revision(initial),
			content_revision(appended_content)
		)),
		"{appended}"
	);
	assert!(!appended.contains("2#"), "compact must suppress previews");

	let dst = format!("{rel_dir}/dst.txt");
	let moved = move_file(src, dst, Some(false)).unwrap();
	assert!(
		moved.contains(&format!("rev={}", content_revision(appended_content))),
		"{moved}"
	);

	let nested = format!("{rel_dir}/nested");
	fs::create_dir_all(WORKSPACE_ROOT.join(&nested)).unwrap();
	let moved_dir = move_file(nested, format!("{rel_dir}/nested2"), Some(false)).unwrap();
	assert!(!moved_dir.contains("rev="), "{moved_dir}");

	fs::remove_dir_all(&abs_dir).unwrap();
}
