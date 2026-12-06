//! Tests for the `rust_edit` tool against throwaway workspaces: exact-span edits,
//! validation failures, revision gates, and sandbox enforcement.

	use super::{RustEditArgs, content_revision, rust_edit_exec};
	use crate::loop_v1::tools::workspace::{SwarmTaskContext, TaskScope, with_task_workspace};
	use std::{
		fs,
		path::{Path, PathBuf},
		sync::atomic::{AtomicU64, Ordering},
		time::{SystemTime, UNIX_EPOCH},
	};

	static NEXT_WS_ID: AtomicU64 = AtomicU64::new(1);

	/// RAII temp workspace (outside the host checkout) removed on drop.
	struct TempWs(PathBuf);

	impl TempWs {
		fn new(tag: &str) -> Self {
			let nanos = SystemTime::now()
				.duration_since(UNIX_EPOCH)
				.expect("clock")
				.as_nanos();
			let id = NEXT_WS_ID.fetch_add(1, Ordering::Relaxed);
			let dir = std::env::temp_dir().join(format!(
				"rse_{tag}_{}_{}_{id}",
				std::process::id(),
				nanos
			));
			fs::create_dir_all(&dir).expect("create temp workspace");
			TempWs(dir)
		}

		fn write(&self, rel: &str, content: &str) {
			let p = self.0.join(rel);
			fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
			fs::write(p, content).expect("write fixture");
		}

		fn read(&self, rel: &str) -> String {
			fs::read_to_string(self.0.join(rel)).expect("read fixture")
		}

		fn path(&self) -> &Path {
			&self.0
		}
	}

	impl Drop for TempWs {
		fn drop(&mut self) {
			let _ = fs::remove_dir_all(&self.0);
		}
	}

	fn args(op: &str, file: &str) -> RustEditArgs {
		RustEditArgs {
			operation: op.to_string(),
			file: file.to_string(),
			item: None,
			replacement: None,
			impl_target: None,
			visibility: None,
			signature: None,
			exports: None,
			dry_run: None,
			expected_revision: None,
			compact: None,
		}
	}

	fn ctx_for(ws: &TempWs) -> SwarmTaskContext {
		SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().expect("canon"))
	}

	const FX_MAIN: &str = "\
//! Widget module docs.
use std::fmt;

/// A widget.
#[derive(Clone)]
pub struct Widget {
\tpub size: u32,
}

impl Widget {
\tpub fn new(size: u32) -> Widget {
\t\tWidget { size }
\t}

\tfn secret(&self) -> &'static str {
\t\t\"brace { inside }\"
\t}
}

#[inline]
pub fn helper(x: u8) -> u32 {
\t(x as u32) + 1
}

pub fn widget_label(w: &Widget) -> String {
\tformat!(\"widget-{}\", w.size) // comment with } brace
}
";

	#[test]
	fn replace_item_replaces_exact_struct_span() {
		let ws = TempWs::new("replace");
		ws.write("src/widget.rs", FX_MAIN);
		let rev = content_revision(FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("Widget".into());
			a.replacement = Some(
				"#[derive(Clone, Debug)]\npub struct Widget {\n\tpub size: u32,\n\tpub label: \
				&'static str,\n}"
					.into(),
			);
			a.expected_revision = Some(rev);
			let out = rust_edit_exec(a).unwrap();

			let new = ws.read("src/widget.rs");
			assert!(new.contains("/// A widget."));
			assert!(new.contains("#[derive(Clone, Debug)]\npub struct Widget {"));
			assert!(!new.contains("#[derive(Clone)]\npub struct Widget"));
			// Everything outside the replaced span is byte-identical.
			for kept in [
				"use std::fmt;",
				"impl Widget {",
				"pub fn helper(x: u8) -> u32 {",
				"\tformat!(\"widget-{}\", w.size) // comment with } brace",
				"\"brace { inside }\"",
			] {
				assert!(new.contains(kept), "lost: {kept}");
			}
			assert_eq!(new.matches("pub struct Widget").count(), 2); // struct + impl header
			syn::parse_file(&new).expect("edited file parses");
			assert!(out.contains("replaced struct `Widget`"), "{out}");
			assert!(out.contains("revision: "), "{out}");
			assert!(out.contains("anchor: "), "{out}");
			assert!(out.contains("[verify: "), "{out}");
		})
		.await;
	}

	#[tokio::test]
	async fn replace_item_method_span() {
		let ws = TempWs::new("replace_m");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("Widget::new".into());
			a.replacement = Some(
				"pub fn new(size: u32) -> Widget {\n\t\tWidget { size, label: \"\" }\n\t}"
					.into(),
			);
			let out = rust_edit_exec(a).unwrap();
			assert!(out.contains("replaced method `Widget::new`"), "{out}");

			let new = ws.read("src/widget.rs");
			assert!(new.contains("Widget { size, label: \"\" }"));
			assert!(new.contains("fn secret(&self) -> &'static str {"));
			assert!(!new.contains("Widget { size }\n\t}"));
			syn::parse_file(&new).expect("edited file parses");
		})
		.await;
	}

	#[tokio::test]
	async fn dry_run_returns_diff_and_writes_nothing() {
		let ws = TempWs::new("dry");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("helper".into());
			a.replacement = Some("pub fn helper(_x: u8) -> u32 {\n\t0\n}".into());
			a.dry_run = Some(true);
			let out = rust_edit_exec(a).unwrap();

			assert_eq!(ws.read("src/widget.rs"), FX_MAIN, "dry run must not write");
			assert!(
				out.contains("rust_edit (dry run, replace_item): src/widget.rs"),
				"{out}"
			);
			assert!(out.contains("would not parse").eq(&false)); // (noop; placeholder for readability)
			assert!(out.contains("--- a/src/widget.rs"), "{out}");
			assert!(out.contains("@@"), "{out}");
			assert!(out.contains("new revision: "), "{out}");
			assert!(out.contains("dry run: no files were written"), "{out}");
			assert!(!out.contains("anchor: "), "{out}");
			assert!(!out.contains("[verify: "), "{out}");
		})
		.await;
	}

	#[tokio::test]
	async fn stale_expected_revision_rejected_without_write() {
		let ws = TempWs::new("stale");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Widget {\n\tpub size: u32,\n}".into());
			a.expected_revision = Some("deadbeef".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("stale `expected_revision`"), "{err}");
			assert_eq!(ws.read("src/widget.rs"), FX_MAIN);

			// Matching revision proceeds.
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Widget {\n\tpub size: u32,\n}".into());
			a.expected_revision = Some(content_revision(FX_MAIN));
			assert!(rust_edit_exec(a).is_ok());
			assert_ne!(ws.read("src/widget.rs"), FX_MAIN);
		})
		.await;
	}

	#[tokio::test]
	async fn missing_and_ambiguous_items_rejected() {
		let ws = TempWs::new("ambig");
		ws.write("src/widget.rs", FX_MAIN);
		ws.write("src/dup.rs", "pub struct Dup {}\n\npub fn Dup() {}\n");

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("Missing".into());
			a.replacement = Some("pub fn missing() {}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("no top-level item named `Missing`"), "{err}");

			let mut a = args("update_visibility", "src/widget.rs");
			a.item = Some("Widget::nope".into());
			a.visibility = Some("pub".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(
				err.contains("no inherent-impl method `Widget::nope`"),
				"{err}"
			);

			let mut a = args("update_visibility", "src/dup.rs");
			a.item = Some("Dup".into());
			a.visibility = Some("pub(crate)".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("ambiguous"), "{err}");
			assert!(err.contains("struct `Dup`"), "{err}");
			assert!(err.contains("fn `Dup`"), "{err}");

			let a = args("replace_item", "src/dup.rs");
			// unchanged fixtures
			assert_eq!(
				ws.read("src/dup.rs"),
				"pub struct Dup {}\n\npub fn Dup() {}\n"
			);
			let _ = a;
		})
		.await;
	}

	#[tokio::test]
	async fn malformed_replacements_rejected_without_write() {
		let ws = TempWs::new("malformed");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Broken {".into());
			assert!(
				rust_edit_exec(a.clone())
					.unwrap_err()
					.to_string()
					.contains("does not parse")
			);

			let mut a = args("change_signature", "src/widget.rs");
			a.item = Some("helper".into());
			a.signature = Some("fn helper(x: u8) -> (".into());
			assert!(
				rust_edit_exec(a.clone())
					.unwrap_err()
					.to_string()
					.contains("function signature")
			);

			let mut a = args("update_visibility", "src/widget.rs");
			a.item = Some("helper".into());
			a.visibility = Some("banana".into());
			assert!(
				rust_edit_exec(a.clone())
					.unwrap_err()
					.to_string()
					.contains("invalid `visibility`")
			);

			let mut a = args("insert_impl_method", "src/widget.rs");
			a.impl_target = Some("Widget".into());
			a.replacement = Some("pub fn broken( {".into());
			assert!(
				rust_edit_exec(a.clone())
					.unwrap_err()
					.to_string()
					.contains("does not parse")
			);

			let mut a = args("create_facade", "src/widget.rs");
			a.exports = Some(vec!["alpha::{A, B}".into()]);
			assert!(
				rust_edit_exec(a.clone())
					.unwrap_err()
					.to_string()
					.contains("simple re-export")
			);

			// None of the failures wrote anything.
			assert_eq!(ws.read("src/widget.rs"), FX_MAIN);
		})
		.await;
	}

	#[tokio::test]
	async fn insert_impl_method_indents_and_rejects_duplicates() {
		let ws = TempWs::new("insert");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("insert_impl_method", "src/widget.rs");
			a.impl_target = Some("Widget".into());
			a.replacement = Some("pub fn area(&self) -> u32 {\n\tself.size\n}".into());
			let out = rust_edit_exec(a).unwrap();
			assert!(out.contains("inserted method `area`"), "{out}");

			let new = ws.read("src/widget.rs");
			assert!(
				new.contains("\n\tpub fn area(&self) -> u32 {\n\t\tself.size\n\t}\n}"),
				"{new}"
			);
			// Comments/strings inside the impl body survive byte-identically.
			assert!(new.contains("\"brace { inside }\""));
			syn::parse_file(&new).expect("edited file parses");

			// Duplicate method rejected.
			let mut dup = args("insert_impl_method", "src/widget.rs");
			dup.impl_target = Some("Widget".into());
			dup.replacement = Some("fn area(&self) -> u32 {\n\tself.size\n}".into());
			let err = rust_edit_exec(dup).unwrap_err().to_string();
			assert!(err.contains("method `area` already exists"), "{err}");
		})
		.await;
	}

	#[tokio::test]
	async fn insert_impl_method_empty_body_ambiguous_and_missing() {
		let ws = TempWs::new("insert_edge");
		ws.write("src/empty.rs", "pub struct Empty {}\n\nimpl Empty {}\n");
		ws.write(
			"src/twin.rs",
			"pub struct Twin {}\n\nimpl Twin {}\n\nimpl Twin {}\n",
		);

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("insert_impl_method", "src/empty.rs");
			a.impl_target = Some("Empty".into());
			a.replacement = Some("pub fn ping() -> bool {\n\t\ttrue\n\t}".into());
			rust_edit_exec(a).unwrap();
			assert_eq!(
				ws.read("src/empty.rs"),
				"pub struct Empty {}\n\nimpl Empty {\n\tpub fn ping() -> bool {\n\t\ttrue\n\t\
				}\n}\n"
			);

			let mut a = args("insert_impl_method", "src/twin.rs");
			a.impl_target = Some("Twin".into());
			a.replacement = Some("pub fn id() -> u8 {\n\t0\n}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("ambiguous `impl_target`"), "{err}");

			let mut a = args("insert_impl_method", "src/twin.rs");
			a.impl_target = Some("Missing".into());
			a.replacement = Some("pub fn id() -> u8 {\n\t0\n}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("no inherent `impl Missing`"), "{err}");
		})
		.await;
	}

	#[tokio::test]
	async fn update_visibility_forms() {
		let ws = TempWs::new("vis");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			// Replace existing `pub` span only.
			let mut a = args("update_visibility", "src/widget.rs");
			a.item = Some("Widget".into());
			a.visibility = Some("pub(crate)".into());
			let out = rust_edit_exec(a).unwrap();
			assert!(
				out.contains("set visibility of struct `Widget` to `pub(crate)`"),
				"{out}"
			);
			let new = ws.read("src/widget.rs");
			assert!(new.contains("#[derive(Clone)]\npub(crate) struct Widget {"));
			assert_eq!(new.replace("pub(crate) struct", "pub struct"), FX_MAIN);

			// `pub` -> `private` removes the token (attrs kept).
			let mut a = args("update_visibility", "src/widget.rs");
			a.item = Some("helper".into());
			a.visibility = Some("private".into());
			rust_edit_exec(a).unwrap();
			let new = ws.read("src/widget.rs");
			assert!(new.contains("#[inline]\nfn helper(x: u8) -> u32 {"));
			assert!(!new.contains("pub fn helper"));

			// Restricted `pub(in ..)` validated and inserted on an inherited-vis method.
			let mut a = args("update_visibility", "src/widget.rs");
			a.item = Some("Widget::secret".into());
			a.visibility = Some("pub(in crate::inner)".into());
			rust_edit_exec(a).unwrap();
			let new = ws.read("src/widget.rs");
			assert!(new.contains("\tpub(in crate::inner) fn secret(&self)"));
			syn::parse_file(&new).expect("edited file parses");

			// Already-private method with `private` is a no-op.
			let mut a = args("update_visibility", "src/widget.rs");
			a.item = Some("helper".into());
			a.visibility = Some("private".into());
			let out = rust_edit_exec(a).unwrap();
			assert!(out.contains("already private"), "{out}");
		})
		.await;
	}

	#[tokio::test]
	async fn change_signature_preserves_body_attrs_comments() {
		let ws = TempWs::new("sig");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			// Bare-signature form: only the header is spliced; body + trailing comment kept.
			let mut a = args("change_signature", "src/widget.rs");
			a.item = Some("widget_label".into());
			a.signature =
				Some("pub fn widget_label(w: &Widget, prefix: &str) -> String".into());
			let out = rust_edit_exec(a).unwrap();
			assert!(
				out.contains("replaced signature of fn `widget_label`"),
				"{out}"
			);

			let new = ws.read("src/widget.rs");
			assert!(new.contains(
				"pub fn widget_label(w: &Widget, prefix: &str) -> String {\n\t\
				format!(\"widget-{}\", w.size) // comment with } brace\n}"
			));
			syn::parse_file(&new).expect("edited file parses");

			// Complete function item form: header spliced, ORIGINAL body kept, provided
			// body discarded, original attributes preserved.
			let mut a = args("change_signature", "src/widget.rs");
			a.item = Some("helper".into());
			a.signature =
				Some("#[inline]\npub fn helper(x: u8) -> u16 {\n\twhatever()\n}".into());
			rust_edit_exec(a).unwrap();
			let new = ws.read("src/widget.rs");
			assert!(
				new.contains("#[inline]\npub fn helper(x: u8) -> u16 {\n\t(x as u32) + 1\n}")
			);
			assert!(!new.contains("whatever()"));
			assert_eq!(
				new.matches("#\\[inline\\]").count(),
				new.matches("#[inline]").count()
			);

			// Method signature change through the impl selector.
			let mut a = args("change_signature", "src/widget.rs");
			a.item = Some("Widget::secret".into());
			a.signature = Some("pub fn secret(&self) -> &'static str".into());
			rust_edit_exec(a).unwrap();
			let new = ws.read("src/widget.rs");
			assert!(new.contains(
				"\tpub fn secret(&self) -> &'static str {\n\t\t\"brace { inside }\"\n\t}"
			));
			syn::parse_file(&new).expect("edited file parses");

			// Non-fn selection rejected.
			let mut a = args("change_signature", "src/widget.rs");
			a.item = Some("Widget".into());
			a.signature = Some("pub fn whatever() {}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("is a struct"), "{err}");
		})
		.await;
	}

	#[tokio::test]
	async fn facade_adds_dedupes_and_skips_existing() {
		let ws = TempWs::new("facade");
		ws.write(
			"src/lib.rs",
			"//! Facade.\nuse std::fmt;\n\npub mod alpha;\n\npub fn vendored() -> u32 {\n\t7\n}\n",
		);
		ws.write("src/none.rs", "pub fn solo() -> u32 {\n\t1\n}\n");
		let original = ws.read("src/lib.rs");

		with_task_workspace(ctx_for(&ws), async {
			let mut a = args("create_facade", "src/lib.rs");
			a.exports = Some(vec![
				"alpha::Widget".into(),
				"alpha::vendored as vendored_fn".into(),
				"alpha::Widget".into(), // duplicate within request
			]);
			let out = rust_edit_exec(a).unwrap();
			assert!(out.contains("added 2 `pub use` re-export(s)"), "{out}");
			assert!(out.contains("1 already present"), "{out}");

			let new = ws.read("src/lib.rs");
			assert_eq!(
				new,
				"//! Facade.\nuse std::fmt;\npub use alpha::Widget;\npub use alpha::vendored as \
				vendored_fn;\n\npub mod alpha;\n\npub fn vendored() -> u32 {\n\t7\n}\n"
			);
			syn::parse_file(&new).expect("edited file parses");

			// Re-running the same exports is a no-op.
			let mut a = args("create_facade", "src/lib.rs");
			a.exports = Some(vec![
				"alpha::Widget".into(),
				"alpha::vendored as vendored_fn".into(),
			]);
			let out = rust_edit_exec(a).unwrap();
			assert!(out.contains("already present; no changes"), "{out}");
			assert_eq!(ws.read("src/lib.rs"), new);

			// No existing use statements: appended at EOF.
			let mut a = args("create_facade", "src/none.rs");
			a.exports = Some(vec!["crate::solo as solo_fn".into()]);
			rust_edit_exec(a).unwrap();
			assert_eq!(
				ws.read("src/none.rs"),
				"pub fn solo() -> u32 {\n\t1\n}\npub use crate::solo as solo_fn;\n"
			);
			assert_eq!(
				original,
				"//! Facade.\nuse std::fmt;\n\npub mod alpha;\n\npub fn vendored() -> u32 {\n\t7\n}\n"
			);
		})
		.await;
	}

	#[tokio::test]
	async fn scope_escape_and_secret_paths_denied() {
		let ws = TempWs::new("scope");
		ws.write("src/allowed/a.rs", FX_MAIN);
		ws.write("src/denied/b.rs", FX_MAIN);
		ws.write(".env.rs", "SECRET = 1\n");
		let canonical = ws.path().canonicalize_plain().expect("canon");
		let scope = TaskScope::try_for_workspace(&canonical, ["src/allowed"], ["src/allowed"])
			.expect("valid scope");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(canonical)
			.with_scope(scope);

		with_task_workspace(ctx, async {
			let mut a = args("replace_item", "src/denied/b.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Widget {\n\tpub size: u32,\n}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("scope"), "{err}");

			let mut a = args("replace_item", "../outside.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Widget {\n\tpub size: u32,\n}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string().to_lowercase();
			assert!(
				err.contains("outside workspace") || err.contains("escapes"),
				"{err}"
			);

			let mut a = args("replace_item", ".env.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Widget {\n\tpub size: u32,\n}".into());
			let err = rust_edit_exec(a).unwrap_err().to_string();
			assert!(err.contains("credential"), "{err}");

			// Scoped write inside the allowed dir still works.
			let mut a = args("replace_item", "src/allowed/a.rs");
			a.item = Some("Widget".into());
			a.replacement = Some("pub struct Widget {\n\tpub size: u32,\n}".into());
			assert!(rust_edit_exec(a).is_ok());
		})
		.await;
	}

	#[tokio::test]
	async fn argument_validation_and_compact_output() {
		let ws = TempWs::new("args");
		ws.write("src/widget.rs", FX_MAIN);

		with_task_workspace(ctx_for(&ws), async {
			let err = rust_edit_exec(args("replace_item", "notes.txt"))
				.unwrap_err()
				.to_string();
			assert!(err.contains("`.rs`"), "{err}");

			let err = rust_edit_exec(args("explode", "src/widget.rs"))
				.unwrap_err()
				.to_string();
			assert!(err.contains("unknown `operation`"), "{err}");

			let err = rust_edit_exec(args("replace_item", "src/widget.rs"))
				.unwrap_err()
				.to_string();
			assert!(err.contains("`item` is required"), "{err}");

			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("helper".into());
			a.replacement = Some("pub fn helper(_x: u8) -> u32 {\n\t0\n}".into());
			a.compact = Some(true);
			let out = rust_edit_exec(a).unwrap();
			assert!(
				out.starts_with(
					"rust_edit (replace_item): src/widget.rs — replaced fn `helper`"
				),
				"{out}"
			);
			assert!(!out.contains("@@"), "{out}");
			assert!(out.contains("(revision "), "{out}");

			let mut a = args("replace_item", "src/widget.rs");
			a.item = Some("helper".into());
			a.replacement = Some("pub fn helper(x: u8) -> u32 {\n\t0\n}".into());
			a.dry_run = Some(true);
			a.compact = Some(true);
			let out = rust_edit_exec(a).unwrap();
			assert!(out.contains("no files written"), "{out}");
		})
		.await;
	}
