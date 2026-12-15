//! The bounded reader a change contract is read with: a regular file of at most a mebibyte,
//! under the root it is read from, and never a credential file.

use std::{
	fs,
	path::{Path, PathBuf},
};

use refinery_base::Error;
use refinery_base::error::Context as _;
use refinery_base::paths::CanonicalizeExt;
use refinery_tools::workspace::is_secret_path;

pub(crate) const MAX_INPUT_BYTES: u64 = 1024 * 1024;

pub fn current_root() -> Result<PathBuf, Error> {
	std::env::current_dir()
		.context("cannot resolve current directory")?
		.canonicalize_plain()
		.context("cannot canonicalize current directory")
}

pub fn read_bounded_regular(root: &Path, raw: &str) -> Result<String, Error> {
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
		.context(format!("cannot inspect input `{}`", candidate.display()))?;
	if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
		return Err(format!(
			"input `{}` must be a regular non-symlink file",
			candidate.display()
		)
		.into());
	}
	if metadata.len() > MAX_INPUT_BYTES {
		return Err(format!("input `{}` exceeds the 1 MiB limit", candidate.display()).into());
	}
	let canonical = candidate.canonicalize_plain().map_err(|error| {
		format!(
			"cannot canonicalize input `{}`: {error}",
			candidate.display()
		)
	})?;
	if !canonical.starts_with(&root) {
		return Err(
			format!("input `{}` escapes its allowed root", canonical.display()).into(),
		);
	}
	if is_secret_path(&canonical) {
		return Err("credential and secret files cannot be used as ProofPatch inputs".into());
	}
	let bytes = fs::read(&canonical)
		.context(format!("cannot read input `{}`", canonical.display()))?;
	if bytes.len() as u64 > MAX_INPUT_BYTES {
		return Err(format!("input `{}` exceeds the 1 MiB limit", canonical.display()).into());
	}
	String::from_utf8(bytes)
		.explained(|_| format!("input `{}` is not valid UTF-8", canonical.display()))
}
