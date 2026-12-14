//! Tests for the `patch_lines` edit spec, the tool, and the hunk application.

use std::fs;

use serde_json::json;

use super::apply::{apply_edits_to_text, build_post_edit_preview};
use super::edit::{EditOp, LineEdit};
use super::tool::{
	PatchLines, PatchLinesArgs, patch_lines_exec, preflight_retained_identity,
	preflight_rollback_identity,
};
use crate::workspace::{LineAnchor, content_revision, display_relative};
use crate::{fs_write::append_to_text, workspace::line_hash};

fn anchor(line_no: usize, text: &str) -> LineAnchor {
	format!("{line_no}#{}", line_hash(text)).parse().unwrap()
}

#[test]
fn line_edit_deserializes_typed_ops_aliases_and_empty_optional_anchors() {
	let h = line_hash("fn b() {}");
	let raw = json!({
		"file": "src/lib.rs",
		"edits": [
			{
				"op": "substitute",
				"start": format!("2#{h}"),
				"end": "",
				"find": "fn b",
				"replace": "pub fn b"
			},
			{
				"op": "append",
				"start": "",
				"replacement": "// eof"
			}
		]
	});
	let parsed: PatchLinesArgs = serde_json::from_value(raw).unwrap();
	assert_eq!(parsed.edits[0].op, EditOp::Sub);
	assert!(parsed.edits[0].end.is_none());
	assert_eq!(parsed.edits[1].op, EditOp::Append);
	assert!(parsed.edits[1].start.is_none());
}

#[test]
fn patch_supports_insert_before_after_and_returns_fresh_anchors() {
	let orig = "fn a() {}\nfn b() {}\nfn c() {}\n";
	let edits = vec![
		LineEdit {
			op: EditOp::InsertBefore,
			start: Some(anchor(2, "fn b() {}")),
			replacement: Some("// before b".to_string()),
			..Default::default()
		},
		LineEdit {
			op: EditOp::InsertAfter,
			start: Some(anchor(2, "fn b() {}")),
			replacement: Some("// after b".to_string()),
			..Default::default()
		},
	];

	let out = apply_edits_to_text(orig, &edits, "test.rs").unwrap();
	assert_eq!(
		out.new_content,
		"fn a() {}\n// before b\nfn b() {}\n// after b\nfn c() {}\n"
	);
	assert_eq!(out.total_lines, 5);
	// Preview contains only the two freshly anchored changed lines, not context.
	assert!(
		out.preview
			.contains(&format!("2#{}|// before b", line_hash("// before b")))
	);
	assert!(
		out.preview
			.contains(&format!("4#{}|// after b", line_hash("// after b")))
	);
	assert!(!out.preview.contains("fn c()"));
	assert!(!out.preview.contains("fn a()"));
}

#[test]
fn post_edit_preview_excludes_surrounding_context() {
	let lines = (1..=40).map(|n| format!("line {}", n)).collect::<Vec<_>>();
	let post_spans = [(19, 20)]; // 0-based half-open: only line 20 changed
	let preview = build_post_edit_preview(&lines, &post_spans);
	assert!(preview.contains(&format!("20#{}|line 20", line_hash("line 20"))));
	assert!(!preview.contains("19#"));
	assert!(!preview.contains("21#"));
	assert!(!preview.contains("line 19"));
	let changed_bytes = preview.len();
	let context_bytes: usize = [18usize, 19, 21, 22]
		.iter()
		.map(|n| {
			let text = format!("line {}", n);
			format!("{}#{}|{}", n, line_hash(&text), text).len() + 1
		})
		.sum();
	let old_style_bytes = changed_bytes + context_bytes;
	println!(
		"patch preview reduction: old_style={old_style_bytes}B changed_only={changed_bytes}B"
	);
	assert!(changed_bytes < old_style_bytes);
}

#[test]
fn patch_supports_sub_micro_edits_and_scoped_replace_all() {
	let orig = "\t\tpub fn compute(cost: f64) -> f64 {\n\t\t\tcost * 1.1 + cost\n\t\t}\n";
	let edits = vec![
		LineEdit {
			op: EditOp::Sub,
			start: Some(anchor(1, "\t\tpub fn compute(cost: f64) -> f64 {")),
			find: Some("pub fn".to_string()),
			replace: Some("pub(crate) fn".to_string()),
			..Default::default()
		},
		LineEdit {
			op: EditOp::Sub,
			start: Some(anchor(2, "\t\t\tcost * 1.1 + cost")),
			find: Some("cost".to_string()),
			replace: Some("spend".to_string()),
			all: true,
			..Default::default()
		},
	];

	let out = apply_edits_to_text(orig, &edits, "micro.rs").unwrap();
	assert_eq!(
		out.new_content,
		"\t\tpub(crate) fn compute(cost: f64) -> f64 {\n\t\t\tspend * 1.1 + spend\n\t\t}\n"
	);

	let ambiguous = vec![LineEdit {
		op: EditOp::Sub,
		start: Some(anchor(2, "\t\t\tcost * 1.1 + cost")),
		find: Some("cost".to_string()),
		replace: Some("spend".to_string()),
		all: false,
		..Default::default()
	}];
	assert!(apply_edits_to_text(orig, &ambiguous, "micro.rs").is_err());
}

#[test]
fn patch_supports_zero_anchor_append_and_append_to_text_helper() {
	let orig = "line 1\nline 2";
	let appended = append_to_text(orig, "line 3\nline 4", true);
	assert_eq!(appended.new_content, "line 1\nline 2\nline 3\nline 4\n");
	assert_eq!(appended.total_lines, 4);
	assert!(
		appended
			.preview
			.contains(&format!("4#{}|line 4", line_hash("line 4")))
	);

	let patch_append = vec![LineEdit {
		op: EditOp::Append,
		replacement: Some("tail line".to_string()),
		..Default::default()
	}];
	let out = apply_edits_to_text("head\n", &patch_append, "tail.txt").unwrap();
	assert_eq!(out.new_content, "head\ntail line\n");
}

#[test]
fn patch_supports_delete_replace_bof_eof_and_rejects_overlaps() {
	let orig = "one\ntwo\nthree\nfour\n";
	let edits = vec![
		LineEdit {
			op: EditOp::Delete,
			start: Some(anchor(1, "one")),
			..Default::default()
		},
		LineEdit {
			op: EditOp::Replace,
			start: Some(anchor(3, "three")),
			end: Some(anchor(4, "four")),
			replacement: Some("THREE_FOUR".to_string()),
			..Default::default()
		},
	];
	let out = apply_edits_to_text(orig, &edits, "test.txt").unwrap();
	assert_eq!(out.new_content, "two\nTHREE_FOUR\n");

	let overlap = vec![
		LineEdit {
			op: EditOp::Replace,
			start: Some(anchor(1, "one")),
			replacement: Some("a".to_string()),
			..Default::default()
		},
		LineEdit {
			op: EditOp::Delete,
			start: Some(anchor(1, "one")),
			..Default::default()
		},
	];
	assert!(apply_edits_to_text(orig, &overlap, "test.txt").is_err());
}

#[test]
fn patch_args_deserialize_verify_and_rollback_flags() {
	let raw = json!({
		"file": "src/lib.rs",
		"edits": [],
		"verify": true,
		"rollback_on_failure": false
	});
	let parsed: PatchLinesArgs = serde_json::from_value(raw).unwrap();
	assert_eq!(parsed.verify, Some(true));
	assert_eq!(parsed.rollback_on_failure, Some(false));
}

#[test]
fn patch_args_deserialize_compact_flag() {
	let raw = json!({
		"file": "src/lib.rs",
		"edits": [],
		"compact": true
	});
	let parsed: PatchLinesArgs = serde_json::from_value(raw).unwrap();
	assert_eq!(parsed.compact, Some(true));
}

#[test]
fn patch_args_deserialize_dry_run_flag() {
	let raw = json!({
		"file": "src/lib.rs",
		"edits": [],
		"dry_run": true
	});
	let parsed: PatchLinesArgs = serde_json::from_value(raw).unwrap();
	assert_eq!(parsed.dry_run, Some(true));
}

#[tokio::test]
async fn patch_lines_dry_run_does_not_modify_disk() {
	let dir = crate::workspace::WORKSPACE_ROOT.join("target/test_patch_dry_run");
	let _ = fs::create_dir_all(&dir);
	let file_path = dir.join("dry_test.txt");
	fs::write(&file_path, "line 1\nline 2\n").unwrap();

	let rel = display_relative(&file_path);
	let args = PatchLinesArgs {
		file: rel,
		edits: vec![LineEdit {
			op: EditOp::Replace,
			start: Some(anchor(2, "line 2")),
			end: None,
			replacement: Some("line 2 modified".to_string()),
			find: None,
			replace: None,
			all: false,
		}],
		expected_rev: None,
		verify: Some(false),
		rollback_on_failure: None,
		compact: Some(false),
		dry_run: Some(true),
	};

	let result = patch_lines_exec(args).await.unwrap();
	assert!(result.contains("patch_lines (dry run): would apply 1 edit"));
	assert!(result.contains("dry run: file was not modified on disk"));
	let old_rev = content_revision("line 1\nline 2\n");
	let new_rev = content_revision("line 1\nline 2 modified\n");
	assert!(result.contains(&format!("rev={old_rev}->{new_rev}; prospective only")));

	// File on disk must remain strictly untouched
	let content_on_disk = fs::read_to_string(&file_path).unwrap();
	assert_eq!(content_on_disk, "line 1\nline 2\n");

	let _ = fs::remove_file(&file_path);
}

#[test]
fn patch_schema_advertises_expected_rev_and_revision_reporting() {
	use rig::tool::Tool;
	let schema = PatchLines.parameters();
	assert_eq!(
		schema["properties"]["expected_rev"]["type"],
		json!("string")
	);
	let required = schema["required"].as_array().expect("required array");
	assert!(required.iter().all(|v| v != "expected_rev"));
	assert!(
		schema["properties"]["expected_rev"]["description"]
			.as_str()
			.is_some_and(|description| description.contains("mismatch")),
		"expected_rev must still say what a mismatch does"
	);
}

#[test]
fn patch_args_deserialize_expected_rev_when_present_or_absent() {
	let parsed: PatchLinesArgs = serde_json::from_value(json!({
		"file": "src/lib.rs",
		"edits": [],
		"expected_rev": "abc123"
	}))
	.unwrap();
	assert_eq!(parsed.expected_rev.as_deref(), Some("abc123"));
	let absent: PatchLinesArgs =
		serde_json::from_value(json!({"file": "f", "edits": []})).unwrap();
	assert_eq!(absent.expected_rev, None);
}

#[test]
fn preflight_identity_messages_distinguish_rollback_from_retained_edit() {
	let rolled_back = preflight_rollback_identity("aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbb");
	assert!(rolled_back.contains("restored rev=aaaaaaaaaaaaaaaa"));
	assert!(rolled_back.contains("prospective rev=bbbbbbbbbbbbbbbb discarded"));
	let retained = preflight_retained_identity("bbbbbbbbbbbbbbbb");
	assert!(retained.contains("edit retained at rev=bbbbbbbbbbbbbbbb"));
	assert!(retained.contains("verification pending"));
}

#[tokio::test]
async fn expected_rev_mismatch_rejects_even_dry_run_without_mutating() {
	use crate::workspace::WORKSPACE_ROOT;
	use std::{
		fs,
		sync::atomic::{AtomicUsize, Ordering},
	};
	static NEXT_SANDBOX: AtomicUsize = AtomicUsize::new(1);
	let id = NEXT_SANDBOX.fetch_add(1, Ordering::Relaxed);
	let rel_dir = format!("target/tool_test_rev_guard_{}_{}", std::process::id(), id);
	let abs_dir = WORKSPACE_ROOT.join(&rel_dir);
	fs::create_dir_all(&abs_dir).unwrap();
	let file_path = abs_dir.join("guard.txt");
	let original = "line 1\nline 2\n";
	fs::write(&file_path, original).unwrap();
	let rel = display_relative(&file_path);
	let edits = vec![LineEdit {
		op: EditOp::Replace,
		start: Some(anchor(2, "line 2")),
		replacement: Some("line 2 edited".into()),
		..Default::default()
	}];
	let current = content_revision(original);

	let stale = PatchLinesArgs {
		file: rel.clone(),
		edits: edits.clone(),
		expected_rev: Some("0000000000000000".into()),
		dry_run: Some(true),
		compact: Some(true),
		..Default::default()
	};
	let err = patch_lines_exec(stale).await.unwrap_err().to_string();
	assert!(err.contains("0000000000000000"), "{err}");
	assert!(err.contains(&current), "{err}");
	assert!(err.contains("re-read"), "{err}");
	assert_eq!(fs::read_to_string(&file_path).unwrap(), original);

	// Empty/whitespace expected_rev follows the usual optional-arg convention = omitted.
	let blank = PatchLinesArgs {
		file: rel,
		edits,
		expected_rev: Some("   ".into()),
		dry_run: Some(true),
		compact: Some(true),
		..Default::default()
	};
	let out = patch_lines_exec(blank).await.unwrap();
	assert!(out.contains(&format!("rev={current}")), "{out}");
	assert_eq!(fs::read_to_string(&file_path).unwrap(), original);

	fs::remove_dir_all(&abs_dir).unwrap();
}

#[tokio::test]
async fn patch_reports_old_to_new_rev_and_compact_keeps_identity() {
	use crate::workspace::WORKSPACE_ROOT;
	use std::{
		fs,
		sync::atomic::{AtomicUsize, Ordering},
	};
	static NEXT_SANDBOX: AtomicUsize = AtomicUsize::new(1);
	let id = NEXT_SANDBOX.fetch_add(1, Ordering::Relaxed);
	let rel_dir = format!("target/tool_test_rev_success_{}_{}", std::process::id(), id);
	let abs_dir = WORKSPACE_ROOT.join(&rel_dir);
	fs::create_dir_all(&abs_dir).unwrap();
	let file_path = abs_dir.join("success.txt");
	let original = "line 1\nline 2\n";
	let updated = "line 1\nline 2 edited\n";
	fs::write(&file_path, original).unwrap();
	let rel = display_relative(&file_path);
	let old_rev = content_revision(original);
	let new_rev = content_revision(updated);
	let edits = vec![LineEdit {
		op: EditOp::Replace,
		start: Some(anchor(2, "line 2")),
		replacement: Some("line 2 edited".into()),
		..Default::default()
	}];

	let args = PatchLinesArgs {
		file: rel.clone(),
		edits: edits.clone(),
		expected_rev: Some(old_rev.clone()),
		compact: Some(true),
		..Default::default()
	};
	let out = patch_lines_exec(args).await.unwrap();
	assert!(out.contains(&format!("rev={old_rev}->{new_rev}")), "{out}");
	assert!(!out.contains("1#"), "compact must suppress previews: {out}");
	assert_eq!(fs::read_to_string(&file_path).unwrap(), updated);

	let stale = PatchLinesArgs {
		file: rel,
		edits,
		expected_rev: Some(old_rev),
		..Default::default()
	};
	assert!(patch_lines_exec(stale).await.is_err());
	assert_eq!(fs::read_to_string(&file_path).unwrap(), updated);

	fs::remove_dir_all(&abs_dir).unwrap();
}
