use super::*;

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
		let shown = canonical.display().to_string().to_lowercase();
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
			// The refusal names the crossed boundary, never the host's own paths.
			let msg = err.to_string().to_lowercase();
			assert!(msg.contains("outside"), "{msg}");
			assert!(!msg.contains(&shown));

			let err = code_context_exec(args_with(&[], &[".env"], &[], None, None, None))
				.unwrap_err();
			assert!(err.to_string().contains("credential"));
		})
		.await;
	}
