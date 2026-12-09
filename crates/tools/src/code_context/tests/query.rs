use super::*;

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
