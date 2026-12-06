//! Where this machine keeps refinery's cache: `~/.cache/refinery`.

use std::path::PathBuf;

/// `~/.cache/refinery`: the engine, the model and the engine's log live here.
pub(crate) fn cache_dir() -> Option<PathBuf> {
	std::env::home_dir().map(|home| home.join(".cache").join("refinery"))
}
