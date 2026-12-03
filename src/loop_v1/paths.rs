//! Canonical paths that other programs can read.
//!
//! [`std::fs::canonicalize`] returns verbatim paths on Windows (`\\?\C:\dir`). Rust reads them;
//! git refuses them ("could not create leading directories of `//?/C:/...`: Invalid argument").
//! Every canonical path in the crate goes through [`canonicalize`] instead, so nothing carries the
//! prefix and a path made in one module still compares equal to one made in another.

use std::{
	io,
	path::{Path, PathBuf},
};

/// [`std::fs::canonicalize`], without the verbatim prefix on Windows.
pub(crate) fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
	Ok(plain(std::fs::canonicalize(path)?))
}

/// The same, as a method, for chains that already end in a path.
pub(crate) trait CanonicalizeExt {
	fn canonicalize_plain(&self) -> io::Result<PathBuf>;
}

impl<T: AsRef<Path>> CanonicalizeExt for T {
	fn canonicalize_plain(&self) -> io::Result<PathBuf> {
		canonicalize(self)
	}
}

/// Drop Windows' verbatim prefix from a path that is already canonical. Elsewhere, and for any
/// other path, it is the path as it came in.
pub(crate) fn plain(path: PathBuf) -> PathBuf {
	#[cfg(windows)]
	{
		let text = path.to_string_lossy();
		if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
			return PathBuf::from(format!(r"\\{rest}"));
		}
		if let Some(rest) = text.strip_prefix(r"\\?\") {
			return PathBuf::from(rest);
		}
	}
	path
}

#[cfg(all(test, windows))]
mod tests {
	use super::*;

	#[test]
	fn plain_drops_the_verbatim_prefix_from_disk_and_unc_paths() {
		assert_eq!(
			plain(PathBuf::from(r"\\?\C:\work\repo\.loop-worktrees")),
			PathBuf::from(r"C:\work\repo\.loop-worktrees")
		);
		assert_eq!(
			plain(PathBuf::from(r"\\?\UNC\server\share\repo")),
			PathBuf::from(r"\\server\share\repo")
		);
		assert_eq!(
			plain(PathBuf::from(r"C:\work\repo")),
			PathBuf::from(r"C:\work\repo")
		);
	}

	#[test]
	fn canonicalize_is_the_std_result_without_the_prefix() {
		let dir = std::env::current_dir().unwrap();
		let ours = canonicalize(&dir).unwrap();
		assert_eq!(ours, plain(std::fs::canonicalize(&dir).unwrap()));
		assert!(!ours.to_string_lossy().starts_with(r"\\?\"));
	}
}
