//! Tests for the `code_context` tool against throwaway workspaces: normalization,
//! budgets, continuation cursors, and sandbox enforcement.

	use super::{
		CodeContextArgs, code_context_exec,
		query::{
			Detail, IncludeSet, encode_cursor, normalize_query, parse_cursor, parse_detail,
			parse_include,
		},
		render::clip_line,
	};
	use crate::loop_v1::paths::CanonicalizeExt;
	use crate::loop_v1::tools::workspace::{
		SwarmTaskContext, TaskScope, content_revision, fnv1a64, with_task_workspace,
	};
	use std::{
		collections::HashSet,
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
				"ccx_{tag}_{}_{}_{id}",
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

		fn path(&self) -> &Path {
			&self.0
		}
	}

	impl Drop for TempWs {
		fn drop(&mut self) {
			let _ = fs::remove_dir_all(&self.0);
		}
	}

	fn args_with(
		symbols: &[&str],
		paths: &[&str],
		include: &[&str],
		detail: Option<&str>,
		budget: Option<usize>,
		continuation: Option<String>,
	) -> CodeContextArgs {
		CodeContextArgs {
			symbols: (!symbols.is_empty())
				.then(|| symbols.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
			paths: (!paths.is_empty())
				.then(|| paths.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
			include: (!include.is_empty())
				.then(|| include.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
			token_budget: budget,
			detail: detail.map(str::to_string),
			continuation,
		}
	}

	fn cursor_of(out: &str) -> Option<String> {
		out.lines()
			.find_map(|l| l.strip_prefix("continue: "))
			.map(|rest| rest.split(' ').next().unwrap_or("").to_string())
	}

	fn cursor_offset(cursor: &str) -> usize {
		cursor.rsplit('.').next().unwrap().parse().unwrap()
	}

	fn qfp_of(out: &str) -> String {
		let idx = out.find("qfp=").expect("header has qfp") + 4;
		out[idx..idx + 8].to_string()
	}

	const META_PREFIXES: [&str; 9] = [
		"code_context",
		"symbols:",
		"paths:",
		"files",
		"scope:",
		"## ",
		"omitted:",
		"continue:",
		"[end of results",
	];

	fn body_lines_of(out: &str) -> Vec<String> {
		out.lines()
			.filter(|l| !META_PREFIXES.iter().any(|p| l.starts_with(p)))
			.map(str::to_string)
			.collect()
	}

	const FIXTURE_MAIN: &str = "\
use std::fmt;
use std::collections::HashSet;

pub mod alpha;
pub mod beta;

pub struct Widget {
\tpub size: u32,
}

impl Widget {
\tpub fn new(size: u32) -> Widget {
\t\tWidget { size }
\t}
}

pub fn widget_label(w: &Widget) -> String {
\tformat!(\"widget-{}\", w.size)
}

pub fn use_widgets() -> u32 {
\tlet w = Widget::new(3);
\tlet label = widget_label(&w);
\tlet _ = label;
\tw.size
}

#[test]
fn widget_new_test() {
\tlet w = Widget::new(7);
\tassert_eq!(w.size, 7);
}

#[test]
fn unrelated_thing_test() {
\tassert_eq!(1 + 1, 2);
}
";

	const FIXTURE_ALPHA: &str = "\
pub fn alpha_value(x: u32) -> u32 {
\tx + 1
}

pub fn call_alpha() -> u32 {
\talpha_value(2) + alpha_value(3)
}
";

	fn seeded_ws(tag: &str) -> TempWs {
		let ws = TempWs::new(tag);
		ws.write("src/lib.rs", FIXTURE_MAIN);
		ws.write("src/alpha.rs", FIXTURE_ALPHA);
		ws
	}

	#[test]
	fn include_detail_and_fingerprint_parsing() {
		assert_eq!(parse_detail(None).unwrap(), Detail::Signatures);
		assert_eq!(parse_detail(Some("full")).unwrap(), Detail::Full);
		assert!(parse_detail(Some("medium")).is_err());

		let defaults = parse_include(None).unwrap();
		assert_eq!(defaults.names(), vec!["definitions"]);
		let all = parse_include(Some(
			&["Definition", "refs", "CALLS", "tests", "import", "modules"]
				.iter()
				.map(|s| s.to_string())
				.collect::<Vec<_>>(),
		))
		.unwrap();
		assert_eq!(
			all.names(),
			vec![
				"definitions",
				"references",
				"calls",
				"tests",
				"imports",
				"module_map"
			]
		);
		let bogus = vec!["bogus".to_string()];
		assert!(parse_include(Some(&bogus)).is_err());
		assert_eq!(IncludeSet::none().names(), Vec::<&str>::new());
		assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
		assert_eq!(content_revision("hello"), content_revision("hello"));
		assert_ne!(content_revision("hello"), content_revision("world"));
		assert!(clip_line(&"x".repeat(400)).contains("… +"));
		assert_eq!(clip_line("short").as_str(), "short");

		// Cursor encode/parse round-trip and validation errors.
		assert_eq!(
			parse_cursor(&encode_cursor(0x0a1b_2c3d, 0x4e5f_6071, 42)).unwrap(),
			(0x0a1b_2c3d, 0x4e5f_6071, 42)
		);
		assert!(parse_cursor("garbage").is_err());
		assert!(parse_cursor("ccx1.zz.aa.1").is_err());
		assert!(parse_cursor("ccx1.0a1b2c3d.4e5f6071.not_a_number").is_err());

		// Normalized fingerprints are order-insensitive but content-sensitive.
		let a = CodeContextArgs {
			symbols: Some(vec!["Widget".into(), "alpha_value".into()]),
			..Default::default()
		};
		let b = CodeContextArgs {
			symbols: Some(vec!["alpha_value".into(), "Widget".into()]),
			..Default::default()
		};
		assert_eq!(
			normalize_query(&a).unwrap().fingerprint,
			normalize_query(&b).unwrap().fingerprint
		);
		let fp_b = normalize_query(&b).unwrap().fingerprint;
		let mut c = b.clone();
		c.detail = Some("full".into());
		assert_ne!(normalize_query(&c).unwrap().fingerprint, fp_b);
		let mut d = b.clone();
		d.token_budget = Some(999);
		assert_ne!(normalize_query(&d).unwrap().fingerprint, fp_b);
	}

	#[tokio::test]
	async fn defaults_are_definitions_only_but_keep_module_context() {
		let ws = seeded_ws("defaults");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let out =
				code_context_exec(args_with(&[], &["src/lib.rs"], &[], None, None, None))
					.unwrap();
			assert!(out.contains("sections=definitions"));
			assert!(out.contains("## definitions"));
			// Narrow default: imports/module_map/usage are explicit opt-in only.
			assert!(!out.contains("sections=definitions,imports,module_map"));
			assert!(!out.contains("## imports"));
			assert!(!out.contains("## module_map"));
			assert!(!out.contains("## references"));
			assert!(!out.contains("## calls"));
			assert!(!out.contains("use std::fmt;"));
			assert!(!out.contains("alpha@"));
			// Broad paths-only exploration still surfaces structure + module declarations.
			assert!(out.contains("src/lib.rs@"));
			assert!(out.contains("pub mod alpha"));
			assert!(out.contains("pub fn widget_label"));
			// signatures detail: declaration present, body absent
			assert!(!out.contains("widget-{}"));

			let broad = code_context_exec(args_with(
				&[],
				&["src/lib.rs"],
				&["definitions", "imports", "module_map"],
				None,
				None,
				None,
			))
			.unwrap();
			assert!(broad.contains("sections=definitions,imports,module_map"));
			assert!(broad.contains("## imports"));
			assert!(broad.contains("use std::fmt;"));
			assert!(broad.contains("## module_map"));
			assert!(broad.contains("alpha@"));
			println!(
				"code_context default reduction: default={}B broad={}B",
				out.len(),
				broad.len()
			);
			assert!(out.len() < broad.len());
		})
		.await;
	}

	#[tokio::test]
	async fn signatures_vs_full_detail_bodies() {
		let ws = seeded_ws("detail");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let sig = code_context_exec(args_with(
				&["Widget::new"],
				&["src"],
				&["definitions"],
				None,
				None,
				None,
			))
			.unwrap();
			assert!(sig.contains("pub fn new(size: u32) -> Widget"));
			assert!(!sig.contains("Widget { size }"));
			assert!(!sig.contains("pub struct Widget"));

			let full = code_context_exec(args_with(
				&["Widget::new"],
				&["src"],
				&["definitions"],
				Some("full"),
				None,
				None,
			))
			.unwrap();
			assert!(full.contains("pub fn new(size: u32) -> Widget"));
			assert!(full.contains("Widget { size }"));
			assert!(full.len() > sig.len());
		})
		.await;
	}

	#[tokio::test]
	async fn references_calls_and_related_tests_sections() {
		let ws = seeded_ws("sections");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let out = code_context_exec(args_with(
				&["alpha_value"],
				&["src"],
				&["references", "calls", "tests", "definitions"],
				None,
				None,
				None,
			))
			.unwrap();
			assert!(out.contains("## references"));
			assert!(out.contains("'alpha_value' at 1 reference line(s)"));
			assert!(out.contains("## calls"));
			assert!(out.contains("'alpha_value' at 1 call site(s)"));
			assert!(out.contains("alpha_value(2)"));
			// No test function relates to `alpha_value`.
			assert!(out.contains("(no related test functions found in scope)"));

			let widget = code_context_exec(args_with(
				&["Widget"],
				&["src"],
				&["tests"],
				None,
				None,
				None,
			))
			.unwrap();
			assert!(widget.contains("widget_new_test"));
			assert!(!widget.contains("unrelated_thing_test"));
		})
		.await;
	}

	#[tokio::test]
	async fn budget_clamp_never_overflow_and_deterministic_continuation() {
		let ws = TempWs::new("budget");
		let mut big = String::from("use std::fmt;\n");
		for i in 0..8 {
			big.push_str(&format!(
				"pub fn big_fn_{i}(x: u32, pad: u32) -> u32 {{\n\tlet y = x + {i};\n\tlet z = \
y * pad;\n\tz + {i}\n}}\n"
			));
		}
		ws.write("src/big.rs", &big);
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			// Budget clamps to the 256-token minimum.
			let out = code_context_exec(args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				None,
				Some(50),
				None,
			))
			.unwrap();
			assert!(out.contains("budget=256"));

			// Multi-slice walk: every slice within caps, cursors strictly advance, no duplicate
			// content, and the union eventually covers every declaration.
			let mut args = args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				Some("full"),
				Some(256),
				None,
			);
			let mut seen: HashSet<String> = HashSet::new();
			let mut last_offset = 0usize;
			let mut slices = 0usize;
			let mut joined = String::new();
			loop {
				slices += 1;
				assert!(slices <= 60, "continuation did not terminate");
				let out = code_context_exec(args.clone()).unwrap();
				assert!(out.len() <= 1024, "byte cap exceeded: {}", out.len());
				assert!(out.chars().count() <= 1024);
				for l in body_lines_of(&out) {
					assert!(
						seen.insert(l.clone()),
						"duplicate content line across slices: {l}"
					);
				}
				joined.push_str(&out);
				joined.push('\n');
				match cursor_of(&out) {
					Some(cursor) => {
						let off = cursor_offset(&cursor);
						assert!(off > last_offset, "cursor must strictly advance");
						last_offset = off;
						args.continuation = Some(cursor);
					}
					None => {
						assert!(out.contains("[end of results"));
						break;
					}
				}
			}
			assert!(slices >= 2, "fixture should span multiple slices");
			for i in 0..8 {
				assert!(joined.contains(&format!("pub fn big_fn_{i}(")));
				assert!(joined.contains(&format!("let y = x + {i};")));
			}
		})
		.await;
	}

	#[tokio::test]
	async fn invalid_query_args_return_actionable_errors() {
		let ws = seeded_ws("invalid");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let err = code_context_exec(CodeContextArgs::default()).unwrap_err();
			assert!(err.to_string().contains("`symbols` or `paths`"));

			let err = code_context_exec(args_with(
				&["Widget"],
				&["src/lib.rs"],
				&["bogus"],
				None,
				None,
				None,
			))
			.unwrap_err();
			assert!(err.to_string().contains("unknown include section 'bogus'"));

			let err = code_context_exec(args_with(
				&["Widget"],
				&["src/lib.rs"],
				&[],
				Some("medium"),
				None,
				None,
			))
			.unwrap_err();
			assert!(err.to_string().contains("unknown detail 'medium'"));

			let many: Vec<String> = (0..13).map(|i| format!("s{i}")).collect();
			let err = code_context_exec(CodeContextArgs {
				symbols: Some(many),
				..Default::default()
			})
			.unwrap_err();
			assert!(err.to_string().contains("too many `symbols` entries"));

			// Clamping is not an error.
			let out = code_context_exec(args_with(
				&[],
				&["src/lib.rs"],
				&["imports"],
				None,
				Some(999_999),
				None,
			))
			.unwrap();
			assert!(out.contains("budget=16000"));
		})
		.await;
	}

	#[tokio::test]
	async fn cursor_validation_errors_are_actionable() {
		let ws = TempWs::new("cursor");
		let mut big = String::new();
		for i in 0..8 {
			big.push_str(&format!(
				"pub fn cursor_fn_{i}(x: u32, pad: u32) -> u32 {{\n\tlet y = x + {i};\n\tlet z = \
y * pad;\n\tz + {i}\n}}\n"
			));
		}
		ws.write("src/big.rs", &big);
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let args = args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				Some("full"),
				Some(256),
				None,
			);
			let out = code_context_exec(args.clone()).unwrap();
			let cursor = cursor_of(&out).expect("multi-slice fixture yields a cursor");

			let garbage = code_context_exec(args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				Some("full"),
				Some(256),
				Some("garbage".to_string()),
			))
			.unwrap_err();
			assert!(
				garbage
					.to_string()
					.contains("invalid continuation cursor 'garbage'")
			);

			// Same cursor, different normalized query → fingerprint mismatch.
			let mismatch = code_context_exec(args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				Some("signatures"),
				Some(256),
				Some(cursor.clone()),
			))
			.unwrap_err();
			assert!(mismatch.to_string().contains("query fingerprint"));

			// Workspace content changed under the cursor → stale plan fingerprint.
			ws.write("src/big.rs", &format!("{big}pub fn late_addition() {{}}\n"));
			let stale = code_context_exec(args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				Some("full"),
				Some(256),
				Some(cursor.clone()),
			))
			.unwrap_err();
			assert!(stale.to_string().contains("changed"));

			// Valid fingerprints but offset beyond the plan end.
			ws.write("src/big.rs", &big);
			let parts: Vec<&str> = cursor.split('.').collect();
			let beyond = format!("{}.{}.{}.99999", parts[0], parts[1], parts[2]);
			let err = code_context_exec(args_with(
				&[],
				&["src/big.rs"],
				&["definitions"],
				Some("full"),
				Some(256),
				Some(beyond),
			))
			.unwrap_err();
			assert!(err.to_string().contains("beyond the end"));
		})
		.await;
	}

	#[tokio::test]
	async fn path_scope_and_secret_sandbox_enforcement() {
		let ws = TempWs::new("scope");
		ws.write("allowed/a.rs", "pub fn in_scope() {}\n");
		ws.write("denied/b.rs", "pub fn out_of_scope() {}\n");
		ws.write(".env", "SECRET_TOKEN=1\n");
		let canonical = ws.path().canonicalize_plain().unwrap();
		let scope = TaskScope::try_for_workspace(&canonical, ["allowed/**"], ["allowed"])
			.expect("valid scope");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(canonical)
			.with_scope(scope);
		with_task_workspace(ctx, async {
			let out = code_context_exec(args_with(&[], &["allowed"], &[], None, None, None))
				.unwrap();
			assert!(out.contains("in_scope"));

			let err =
				code_context_exec(args_with(&[], &["denied/b.rs"], &[], None, None, None))
					.unwrap_err();
			assert!(err.to_string().contains("task scope"));

			let err = code_context_exec(args_with(&["in_scope"], &[], &[], None, None, None))
				.unwrap_err();
			assert!(err.to_string().contains("task read scope"));

			let err =
				code_context_exec(args_with(&[], &["../outside.rs"], &[], None, None, None))
					.unwrap_err();
			let msg = err.to_string().to_lowercase();
			assert!(msg.contains("outside workspace") || msg.contains("escapes"));

			let err = code_context_exec(args_with(&[], &[".env"], &[], None, None, None))
				.unwrap_err();
			assert!(err.to_string().contains("credential"));
		})
		.await;
	}

	#[tokio::test]
	async fn dedupes_repeated_symbols_paths_and_groups_by_file() {
		let ws = seeded_ws("dedup");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let out = code_context_exec(args_with(
				&["Widget", "Widget"],
				&["src/lib.rs", "src/lib.rs", "src"],
				&["definitions", "references", "imports"],
				None,
				None,
				None,
			))
			.unwrap();
			// Repeated symbol + overlapping paths resolve to a single definition entry each.
			assert!(out.contains("## definitions (2 entries)"));
			assert_eq!(out.matches("pub struct Widget").count(), 1);
			assert_eq!(out.matches("impl Widget").count(), 1);
			assert_eq!(out.matches("src/lib.rs@").count(), 1);
			// References are grouped once per file.
			assert_eq!(out.matches("'Widget' at").count(), 1);
			assert_eq!(out.matches("## references (1 entries)").count(), 1);
			assert_eq!(out.matches("## imports (1 entries)").count(), 1);
		})
		.await;
	}

	#[tokio::test]
	async fn missing_symbol_and_non_rust_scope_notes() {
		let ws = seeded_ws("missing");
		ws.write("README.md", "docs only\n");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let out =
				code_context_exec(args_with(&["does_not_exist"], &[], &[], None, None, None))
					.unwrap();
			assert!(out.contains("(0 definitions found for 'does_not_exist' in scope)"));
			assert!(out.contains("files: (no Rust source files in scope)"));

			let out = code_context_exec(args_with(&[], &["README.md"], &[], None, None, None))
				.unwrap();
			assert!(out.contains("files: (no Rust source files in scope)"));
		})
		.await;
	}

	#[tokio::test]
	async fn reordered_args_share_fingerprint_and_continuation() {
		let ws = seeded_ws("reorder");
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			let a = args_with(
				&["Widget", "alpha_value"],
				&["src"],
				&["definitions"],
				Some("full"),
				Some(256),
				None,
			);
			let b = args_with(
				&["alpha_value", "Widget"],
				&["src"],
				&["definitions"],
				Some("full"),
				Some(256),
				None,
			);
			let out_a = code_context_exec(a).unwrap();
			let out_b = code_context_exec(b.clone()).unwrap();
			assert_eq!(qfp_of(&out_a), qfp_of(&out_b));

			let cursor = cursor_of(&out_a);
			if let Some(cursor) = cursor {
				let resumed = code_context_exec(CodeContextArgs {
					continuation: Some(cursor),
					..b
				})
				.unwrap();
				assert!(resumed.contains("(slice from offset"));
				// Continuations never duplicate prior slice content.
				let first_body: HashSet<String> = body_lines_of(&out_a).into_iter().collect();
				for l in body_lines_of(&resumed) {
					assert!(!first_body.contains(&l), "continuation duplicated: {l}");
				}
			}
		})
		.await;
	}

	#[tokio::test]
	async fn utf8_long_line_safety_under_min_budget() {
		let ws = TempWs::new("utf8");
		let crabs = "🦀".repeat(200);
		let long_a = "A".repeat(400);
		let cjk = "配置说明文字".repeat(60);
		ws.write(
			"src/u.rs",
			&format!(
				"pub fn unicode_marker() -> String {{\n\tlet s = \"{crabs}\";\n\tlet t = \
\"{long_a}\";\n\tlet c = \"{cjk}\";\n\tformat!(\"{{s}}{{t}}{{c}}\")\n}}\n"
			),
		);
		let ctx = SwarmTaskContext::new_root(1, 4)
			.with_worktree(ws.path().canonicalize_plain().unwrap());
		with_task_workspace(ctx, async {
			// Walk all continuation slices under the 256-token minimum: every slice stays within
			// byte/char caps and clips lines UTF-8-safely; the union retains multi-byte content.
			let mut args = args_with(
				&[],
				&["src/u.rs"],
				&["definitions"],
				Some("full"),
				Some(256),
				None,
			);
			let mut joined = String::new();
			let mut slices = 0usize;
			loop {
				slices += 1;
				assert!(slices <= 20, "continuation did not terminate");
				let out = code_context_exec(args.clone()).unwrap();
				assert!(out.len() <= 1024, "byte cap exceeded: {}", out.len());
				assert!(out.chars().count() <= 1024);
				for l in out.lines() {
					assert!(l.chars().count() <= 175, "line not clipped: {l:?}");
				}
				joined.push_str(&out);
				joined.push('\n');
				match cursor_of(&out) {
					Some(cursor) => args.continuation = Some(cursor),
					None => {
						assert!(out.contains("[end of results"));
						break;
					}
				}
			}
			assert!(
				slices >= 2,
				"multi-byte fixture should span multiple slices"
			);
			assert!(joined.contains("unicode_marker"));
			assert!(
				joined.contains('…'),
				"clipped lines must carry an omitted marker"
			);
			assert!(joined.contains("🦀"));
			assert!(joined.contains("配置说明文字"));
		})
		.await;
	}
