//! The workspace root a tool resolves its paths against.

use std::{env, path::PathBuf, sync::LazyLock};

#[cfg(feature = "test-support")]
use std::path::Path;

use crate::paths::CanonicalizeExt;

/// Canonical root directory of the active workspace, captured on first tool access.
pub static WORKSPACE_ROOT: LazyLock<PathBuf> = LazyLock::new(|| {
	root_of_a_crate_test().unwrap_or_else(|| {
		match env::current_dir().and_then(|p| p.canonicalize_plain()) {
			Ok(root) => root,
			Err(error) => panic!(
				"refinery could not work out which folder it is running in: {error}. This \
				 usually means the folder was renamed or deleted while refinery was running. \
				 Change into a folder that exists (`cd ~`) and start refinery again."
			),
		}
	})
});

/// The repository's root, for a test binary that runs in a crate's folder. The crates' tests
/// were written when everything was one package at the repository's root, and the tools resolve
/// a relative path against that root, so a binary started inside `crates/` gets the root of the
/// repository that was built. The working directory is left where it is: it is one value for the
/// whole process, and tests run side by side. Built without `test-support`, this is `None`.
#[cfg(feature = "test-support")]
fn root_of_a_crate_test() -> Option<PathBuf> {
	// `CARGO_MANIFEST_DIR` is `<root>/crates/base`: its parent is `crates`, the root is above.
	let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
		.parent()?
		.to_path_buf();
	let root = crates.parent()?.canonicalize_plain().ok()?;
	let here = env::current_dir().ok()?;
	let runs_in = |folder: &Path| here.starts_with(folder);
	// The working directory may name the folder through a link, so ask both ways.
	let in_a_crate =
		runs_in(&crates) || crates.canonicalize_plain().is_ok_and(|c| runs_in(&c));
	in_a_crate.then_some(root)
}

#[cfg(not(feature = "test-support"))]
fn root_of_a_crate_test() -> Option<PathBuf> {
	None
}
