//! The bounded reader a change contract is read with: a regular file of at most a mebibyte,
//! under the root it is read from, and never a credential file.

use std::{
	fs,
	path::{Path, PathBuf},
};

use refinery_base::paths::CanonicalizeExt;
use refinery_tools::workspace::is_secret_path;

pub(crate) const MAX_INPUT_BYTES: u64 = 1024 * 1024;

pub fn current_root() -> Result<PathBuf, String> {
	std::env::current_dir()
		.map_err(|error| format!("cannot resolve current directory: {error}"))?
		.canonicalize_plain()
		.map_err(|error| format!("cannot canonicalize current directory: {error}"))
}

pub fn read_bounded_regular(root: &Path, raw: &str) -> Result<String, String> {
	if raw.trim().is_empty() {
		return Err("input path must not be empty".into());
	}
	let root = root.canonicalize_plain().map_err(|error| {
		format!(
			"cannot canonicalize input root `{}`: {error}",
			root.display()
		)
	})?;
	let candidate = if Path::new(raw).is_absolute() {
		PathBuf::from(raw)
	} else {
		root.join(raw)
	};
	let metadata = fs::symlink_metadata(&candidate)
		.map_err(|error| format!("cannot inspect input `{}`: {error}", candidate.display()))?;
	if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
		return Err(format!(
			"input `{}` must be a regular non-symlink file",
			candidate.display()
		));
	}
	if metadata.len() > MAX_INPUT_BYTES {
		return Err(format!(
			"input `{}` exceeds the 1 MiB limit",
			candidate.display()
		));
	}
	let canonical = candidate.canonicalize_plain().map_err(|error| {
		format!(
			"cannot canonicalize input `{}`: {error}",
			candidate.display()
		)
	})?;
	if !canonical.starts_with(&root) {
		return Err(format!(
			"input `{}` escapes its allowed root",
			canonical.display()
		));
	}
	if is_secret_path(&canonical) {
		return Err("credential and secret files cannot be used as ProofPatch inputs".into());
	}
	let bytes = fs::read(&canonical)
		.map_err(|error| format!("cannot read input `{}`: {error}", canonical.display()))?;
	if bytes.len() as u64 > MAX_INPUT_BYTES {
		return Err(format!(
			"input `{}` exceeds the 1 MiB limit",
			canonical.display()
		));
	}
	String::from_utf8(bytes)
		.map_err(|_| format!("input `{}` is not valid UTF-8", canonical.display()))
}
