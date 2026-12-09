use super::*;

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
