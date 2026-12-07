//! End-to-end tool harness tests exercising real `serde` tool args and filesystem round-trips.

use std::{
	fs,
	path::PathBuf,
	sync::atomic::{AtomicUsize, Ordering},
};

use rig::tool::{Tool, ToolContext};
use serde_json::json;

use super::{
	ast_query::AstQuery,
	diff::WorkspaceDiff,
	fs_read::ReadFile,
	fs_write::{PatchLines, append_file, delete_file, move_file, write_file},
	grep::grep,
	outline::file_outline,
	workspace::{WORKSPACE_ROOT, line_hash},
};

static NEXT_SANDBOX_ID: AtomicUsize = AtomicUsize::new(1);

/// RAII temporary sandbox directory inside `target/tool_test_sandboxes/` (within `WORKSPACE_ROOT`,
/// ignored by default directory/grep walks, and automatically removed on `Drop`).
struct TestSandbox {
	rel_dir: String,
	abs_dir: PathBuf,
}

impl TestSandbox {
	fn new(name: &str) -> Self {
		let id = NEXT_SANDBOX_ID.fetch_add(1, Ordering::Relaxed);
		let pid = std::process::id();
		let rel_dir = format!("target/tool_test_sandboxes/{name}_{pid}_{id}");
		let abs_dir = WORKSPACE_ROOT.join(&rel_dir);
		fs::create_dir_all(&abs_dir).expect("create test sandbox dir");
		Self { rel_dir, abs_dir }
	}

	fn path(&self, child: &str) -> String {
		format!("{}/{child}", self.rel_dir)
	}
}

impl Drop for TestSandbox {
	fn drop(&mut self) {
		let _ = fs::remove_dir_all(&self.abs_dir);
	}
}

#[tokio::test]
async fn end_to_end_tool_roundtrip_outline_symbol_read_sub_patch_append_move_delete() {
	let sb = TestSandbox::new("roundtrip");
	let file_a = sb.path("sample.rs");
	let file_b = sb.path("renamed.rs");

	let initial_code = "\
use std::fmt;

/// Compute greeting text.
#[inline]
pub fn make_greeting(who: &str) -> String {
\tformat!(\"hello {who}\")
}
";

	// 1. Write file & verify `[verify: ...]` reminder is attached for `.rs` mutations
	let write_res = write_file(file_a.clone(), initial_code.to_string()).unwrap();
	assert!(write_res.contains("wrote:"));
	assert!(write_res.contains("[verify:"));

	// 2. Outline file & check import block + `[#[attr] ...]` anchor
	let outline_res = file_outline(file_a.clone(), Some(2)).unwrap();
	assert!(outline_res.contains("use ... (1 import)"));
	assert!(outline_res.contains("pub fn make_greeting"));
	assert!(outline_res.contains("[#[attr] 4#"));

	// 3. One-turn `ReadFile` via `serde` `symbol` lookup (must include `///` doc + `#[inline]`)
	let mut ctx = ToolContext::default();
	let read_args = serde_json::from_value(json!({
		"file": file_a,
		"symbol": "make_greeting"
	}))
	.unwrap();
	let sym_out = ReadFile.call(&mut ctx, read_args).await.unwrap();
	assert!(sym_out.contains("lines 3..7 of 7"));

	// 4. Surgical `PatchLines` via `serde` `op: "sub"` + `op: "append"` in a single atomic batch
	let body_line = "\tformat!(\"hello {who}\")";
	let body_anchor = format!("6#{}", line_hash(body_line));
	let patch_args = serde_json::from_value(json!({
		"file": file_a,
		"edits": [
			{
				"op": "sub",
				"start": body_anchor,
				"find": "hello",
				"replace": "welcome"
			},
			{
				"op": "append",
				"replacement": "\npub const TAG: &str = \"v2\";"
			}
		]
	}))
	.unwrap();
	let patch_out = PatchLines.call(&mut ctx, patch_args).await.unwrap();
	assert!(patch_out.contains("applied 2 edits"));

	// 4b. Verify `WorkspaceDiff` reports changes for the sandboxed file
	let diff_args = serde_json::from_value(json!({
		"path": file_a,
		"stat": true
	}))
	.unwrap();
	let diff_out = WorkspaceDiff.call(&mut ctx, diff_args).await.unwrap();
	assert!(!diff_out.is_empty());

	// 5. `append_file` + `grep` on the sandboxed file
	let app_out = append_file(
		file_a.clone(),
		"pub fn extra() -> &'static str { TAG }".to_string(),
		Some(true),
		None,
	)
	.unwrap();
	assert!(app_out.contains("appended:"));

	let grep_out = grep(
		"welcome|TAG".to_string(),
		Some(file_a.clone()),
		None,
		Some(0),
		Some(false),
		Some(false),
		Some(10),
	)
	.unwrap();
	assert!(grep_out.contains("3 matches"));

	// 6. `move_file` -> `delete_file`
	let mv_out = move_file(file_a, file_b.clone(), Some(false)).unwrap();
	assert!(mv_out.contains("moved:"));

	let del_out = delete_file(file_b, Some(false)).unwrap();
	assert!(del_out.contains("deleted file:"));
}

#[tokio::test]
async fn ast_query_extracts_clean_signatures_and_validates_syntax() {
	let sb = TestSandbox::new("ast_query");
	let file_path = sb.path("lib_demo.rs");

	let code = r#"
pub struct UserRecord {
	pub id: u64,
	pub name: String,
}

impl UserRecord {
	pub fn display_name(&self) -> &str {
		&self.name
	}
}

pub fn calculate_score(user: &UserRecord, multiplier: f64) -> f64 {
	user.id as f64 * multiplier
}
"#;

	write_file(file_path.clone(), code.to_string()).unwrap();

	let mut ctx = ToolContext::default();

	// 1. AST Query: signatures mode
	let sig_args = serde_json::from_value(json!({
		"file": file_path,
		"mode": "signatures"
	}))
	.unwrap();
	let sig_out = AstQuery.call(&mut ctx, sig_args).await.unwrap();
	assert!(sig_out.contains("pub struct UserRecord"));
	assert!(sig_out.contains("pub id: u64"));
	assert!(sig_out.contains("pub fn calculate_score"));

	// 2. AST Query: impls mode
	let impl_args = serde_json::from_value(json!({
		"file": file_path,
		"mode": "impls"
	}))
	.unwrap();
	let impl_out = AstQuery.call(&mut ctx, impl_args).await.unwrap();
	assert!(impl_out.contains("impl UserRecord"));
	assert!(impl_out.contains("pub fn display_name"));

	// 3. AST Query: syntax validation
	let val_args = serde_json::from_value(json!({
		"code": "fn calculate() { let _x = 42; }",
		"mode": "validate"
	}))
	.unwrap();
	let val_out = AstQuery.call(&mut ctx, val_args).await.unwrap();
	assert!(val_out.contains("syntax valid ✓"));

	let bad_val_args = serde_json::from_value(json!({
		"code": "fn unclosed(",
		"mode": "validate"
	}))
	.unwrap();
	let bad_val_out = AstQuery.call(&mut ctx, bad_val_args).await.unwrap();
	assert!(bad_val_out.contains("syntax error"));
}
