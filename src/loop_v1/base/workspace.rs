//! The workspace root a tool resolves its paths against.

use std::{env, path::PathBuf, sync::LazyLock};

use crate::loop_v1::base::paths::CanonicalizeExt;

/// Canonical root directory of the active workspace, captured on first tool access.
pub(crate) static WORKSPACE_ROOT: LazyLock<PathBuf> = LazyLock::new(|| {
	env::current_dir()
		.and_then(|p| p.canonicalize_plain())
		.expect("failed to resolve canonical workspace root")
});
