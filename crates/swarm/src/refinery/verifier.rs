//! Default Cargo verifier used by the Refinery batch runner.

use std::{future::Future, path::Path, pin::Pin};

use refinery_base::Error;
use refinery_tools::{
	cargo::{cargo_verify, verify_output_is_green},
	workspace::{SwarmTaskContext, with_task_workspace},
};

/// Verify a candidate against the Refinery worktree.
///
/// The bar is the project's own gate: `cargo fmt --all`, `cargo clippy --workspace
/// --all-targets -- -D warnings`, and `cargo test --workspace`. A per-task acceptance filter
/// runs the same pipeline with a test filter, which by design never carries the full-suite
/// badge, so it is judged by the targeted badge instead.
pub(super) fn default_cargo_verifier<'a>(
	refinery_crate_root: &'a Path,
	acceptance_filter: Option<&'a str>,
) -> Pin<Box<dyn Future<Output = Result<(), Error>> + Send + 'a>> {
	let crate_root = refinery_crate_root.to_path_buf();
	let filter = acceptance_filter.map(str::to_string);
	Box::pin(async move {
		// A crate root with no manifest would verify nothing at all, so it fails closed.
		if !crate_root.join("Cargo.toml").is_file() {
			return Err(Error::from(format!(
				"the Refinery crate root {} has no Cargo.toml; refusing to verify nothing",
				crate_root.display()
			)));
		}
		let filtered = filter.is_some();
		let ctx = SwarmTaskContext::new_root(0, 1).with_worktree(crate_root);
		let out = with_task_workspace(ctx, async move {
			cargo_verify(Some(true), Some(true), filter).await
		})
		.await?;

		if verify_output_is_green(&out, filtered) {
			Ok(())
		} else {
			Err(out.into())
		}
	})
}
