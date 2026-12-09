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
	use refinery_base::paths::CanonicalizeExt;
	use crate::workspace::{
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

mod query;
mod budget;
mod rejects;
