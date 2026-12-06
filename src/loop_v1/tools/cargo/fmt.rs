//! Scoped Rust file collection and `cargo fmt` runners, including fmt-scope signatures.

use std::path::Path;

use rig::tool::ToolExecutionError;

use crate::loop_v1::tools::workspace::{
	IGNORED_DIRS, active_cargo_lock, active_task_scope, is_secret_path, workspace_root,
};

use super::manifest::Sha256;
use super::run::{env_timeout, run_cargo_command};

#[cfg(test)]
use crate::loop_v1::paths::CanonicalizeExt;

const DEFAULT_FMT_TIMEOUT_SECS: u64 = 60;

fn collect_scoped_rust_files(
	root: &Path,
	current: &Path,
	scope: &super::super::workspace::TaskScope,
	out: &mut Vec<String>,
) {
	let Ok(entries) = std::fs::read_dir(current) else {
		return;
	};
	let mut sorted: Vec<_> = entries.flatten().collect();
	sorted.sort_by_key(|e| e.file_name());
	for entry in sorted {
		let Ok(ft) = entry.file_type() else {
			continue;
		};
		if ft.is_symlink() {
			continue;
		}
		let path = entry.path();
		let fname = entry.file_name();
		let fname_str = fname.to_string_lossy();
		let Ok(rel_raw) = path.strip_prefix(root) else {
			continue;
		};
		let rel = rel_raw.to_string_lossy().replace('\\', "/");
		if ft.is_dir() {
			if IGNORED_DIRS.contains(&fname_str.as_ref()) || !scope.overlaps_write_rel(&rel) {
				continue;
			}
			collect_scoped_rust_files(root, &path, scope, out);
		} else if ft.is_file()
			&& path.extension().and_then(|e| e.to_str()) == Some("rs")
			&& !is_secret_path(&path)
			&& scope.allows_write_rel(&rel)
		{
			out.push(rel);
		}
	}
}

pub(super) fn compute_fmt_scope_signature(
	active_root: &Path,
	auto_fmt: bool,
) -> Option<String> {
	if !auto_fmt {
		return None;
	}
	let scope = active_task_scope()?;
	if !scope.has_explicit_owns() {
		return None;
	}
	let mut rs_files = Vec::new();
	collect_scoped_rust_files(active_root, active_root, &scope, &mut rs_files);
	let mut hasher = Sha256::new();
	hasher.update_field(b"scoped-fmt-v1");
	for file in &rs_files {
		hasher.update_field(file.as_bytes());
	}
	Some(format!("scoped:{}", hasher.finalize_hex()))
}

pub(super) async fn run_fmt_unlocked() -> Result<Option<String>, ToolExecutionError> {
	let timeout = env_timeout("LOOP_CARGO_FMT_TIMEOUT_SECS", DEFAULT_FMT_TIMEOUT_SECS);
	let out = if let Some(scope) = active_task_scope()
		&& scope.has_explicit_owns()
	{
		let active_root = workspace_root();
		let mut rs_files = Vec::new();
		collect_scoped_rust_files(&active_root, &active_root, &scope, &mut rs_files);
		if rs_files.is_empty() {
			return Ok(None);
		}
		let mut args: Vec<&str> = Vec::with_capacity(rs_files.len() + 2);
		args.push("fmt");
		args.push("--");
		for file in &rs_files {
			args.push(file.as_str());
		}
		run_cargo_command(&args, timeout, "cargo fmt").await?
	} else {
		run_cargo_command(&["fmt"], timeout, "cargo fmt").await?
	};

	if out.status.success() {
		Ok(None)
	} else {
		Ok(Some(
			String::from_utf8_lossy(&out.stderr).trim().to_string(),
		))
	}
}

/// Run `cargo fmt`, returning `Ok(None)` on success or `Ok(Some(stderr))` if rustfmt failed.
pub(crate) async fn run_fmt_internal() -> Result<Option<String>, ToolExecutionError> {
	let _lock = active_cargo_lock().lock_owned().await;
	run_fmt_unlocked().await
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn scoped_fmt_collector_only_returns_owned_rust_files() {
		let unique = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.unwrap()
			.as_nanos();
		let tmp = std::env::temp_dir().join(format!("loop-scoped-fmt-{unique}"));
		std::fs::create_dir_all(tmp.join("src/owned")).unwrap();
		std::fs::create_dir_all(tmp.join("src/other")).unwrap();
		std::fs::write(tmp.join("src/owned/a.rs"), "pub fn a() {}\n").unwrap();
		std::fs::write(tmp.join("src/owned/notes.md"), "# notes\n").unwrap();
		std::fs::write(tmp.join("src/other/b.rs"), "pub fn b() {}\n").unwrap();
		let canon = tmp.canonicalize_plain().unwrap();

		let scope = crate::loop_v1::tools::workspace::TaskScope::try_for_workspace(
			&canon,
			["src/owned"],
			Vec::<String>::new(),
		)
		.unwrap();
		let mut files = Vec::new();
		collect_scoped_rust_files(&canon, &canon, &scope, &mut files);
		assert_eq!(files, vec!["src/owned/a.rs".to_string()]);

		let docs_only = crate::loop_v1::tools::workspace::TaskScope::try_for_workspace(
			&canon,
			["src/owned/notes.md"],
			Vec::<String>::new(),
		)
		.unwrap();
		let mut docs_files = Vec::new();
		collect_scoped_rust_files(&canon, &canon, &docs_only, &mut docs_files);
		assert!(docs_files.is_empty());

		let _ = std::fs::remove_dir_all(&canon);
	}
}
