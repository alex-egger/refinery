//! Default Cargo verifier used by the Refinery batch runner.

use std::{future::Future, path::Path, pin::Pin};

use crate::loop_v1::tools::{
	cargo::cargo_verify,
	workspace::{SwarmTaskContext, with_task_workspace},
};

pub(super) fn default_cargo_verifier<'a>(
	refinery_crate_root: &'a Path,
	acceptance_filter: Option<&'a str>,
) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
	let crate_root = refinery_crate_root.to_path_buf();
	let filter = acceptance_filter.map(str::to_string);
	Box::pin(async move {
		if !crate_root.join("Cargo.toml").is_file() {
			return Ok(());
		}
		let ctx = SwarmTaskContext::new_root(0, 1).with_worktree(crate_root);
		let out = with_task_workspace(ctx, async move {
			cargo_verify(Some(true), Some(false), filter).await
		})
		.await
		.map_err(|e| e.to_string())?;

		if out.contains("[workspace verified ✓]") {
			Ok(())
		} else {
			Err(out)
		}
	})
}
