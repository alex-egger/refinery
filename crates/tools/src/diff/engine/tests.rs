use super::*;

#[test]
fn test_identical_texts_produce_no_diff() {
	let text = "alpha\nbeta\ngamma\n";
	let diff = generate_file_diff("test.txt", Some(text), Some(text), 3);
	assert!(diff.is_none());
}

#[test]
fn test_insertion_diff() {
	let old = "alpha\nbeta\n";
	let new = "alpha\nmiddle\nbeta\n";
	let diff = generate_file_diff("test.txt", Some(old), Some(new), 3).unwrap();
	assert_eq!(diff.insertions, 1);
	assert_eq!(diff.deletions, 0);
	assert_eq!(diff.status, DiffStatus::Modified);
	let rendered = diff.render_unified();
	assert!(rendered.contains("+middle"));
}

#[test]
fn test_deletion_diff() {
	let old = "alpha\nmiddle\nbeta\n";
	let new = "alpha\nbeta\n";
	let diff = generate_file_diff("test.txt", Some(old), Some(new), 3).unwrap();
	assert_eq!(diff.insertions, 0);
	assert_eq!(diff.deletions, 1);
	let rendered = diff.render_unified();
	assert!(rendered.contains("-middle"));
}

#[test]
fn test_new_file_diff() {
	let new = "new line 1\nnew line 2\n";
	let diff = generate_file_diff("new.txt", None, Some(new), 3).unwrap();
	assert_eq!(diff.status, DiffStatus::Added);
	assert_eq!(diff.insertions, 2);
	assert_eq!(diff.deletions, 0);
	let rendered = diff.render_unified();
	assert!(rendered.contains("--- /dev/null"));
	assert!(rendered.contains("+++ b/new.txt"));
}

#[test]
fn test_deleted_file_diff() {
	let old = "old line 1\nold line 2\n";
	let diff = generate_file_diff("old.txt", Some(old), None, 3).unwrap();
	assert_eq!(diff.status, DiffStatus::Deleted);
	assert_eq!(diff.insertions, 0);
	assert_eq!(diff.deletions, 2);
	let rendered = diff.render_unified();
	assert!(rendered.contains("--- a/old.txt"));
	assert!(rendered.contains("+++ /dev/null"));
}

#[test]
fn test_diff_crlf_handling() {
	let old = "line 1\r\nline 2\r\nline 3\r\n";
	let new = "line 1\nmodified 2\nline 3\n";
	let diff = generate_file_diff("crlf.txt", Some(old), Some(new), 1).unwrap();
	assert_eq!(diff.insertions, 1);
	assert_eq!(diff.deletions, 1);
	let rendered = diff.render_unified();
	assert!(rendered.contains("-line 2"));
	assert!(rendered.contains("+modified 2"));
}

#[test]
fn test_diff_discontinuous_hunks() {
	let mut old_lines = Vec::new();
	for i in 1..=40 {
		old_lines.push(format!("line {i}"));
	}
	let mut new_lines = old_lines.clone();
	new_lines[3] = "line 4 changed".to_string();
	new_lines[35] = "line 36 changed".to_string();

	let old_text = old_lines.join("\n") + "\n";
	let new_text = new_lines.join("\n") + "\n";

	let diff = generate_file_diff("discont.txt", Some(&old_text), Some(&new_text), 2).unwrap();
	assert_eq!(diff.hunks.len(), 2);
	assert_eq!(diff.insertions, 2);
	assert_eq!(diff.deletions, 2);
}

#[test]
fn test_diff_large_divergent_lines_fallback() {
	let old_lines: Vec<String> = (0..2100).map(|i| format!("old line {i}")).collect();
	let new_lines: Vec<String> = (0..2100).map(|i| format!("new line {i}")).collect();
	let old_refs: Vec<&str> = old_lines.iter().map(|s| s.as_str()).collect();
	let new_refs: Vec<&str> = new_lines.iter().map(|s| s.as_str()).collect();

	let ops = compute_line_diff(&old_refs, &new_refs);
	assert_eq!(ops.len(), 4200);
	assert!(matches!(ops[0], DiffOp::Delete(_)));
	assert!(matches!(ops[2100], DiffOp::Insert(_)));
}
