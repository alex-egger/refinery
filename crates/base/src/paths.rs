//! Canonical paths that other programs can read.
//!
//! [`std::fs::canonicalize`] returns verbatim paths on Windows (`\\?\C:\dir`). Rust reads them;
//! git refuses them ("could not create leading directories of `//?/C:/...`: Invalid argument").
//! Every canonical path in the crate goes through [`canonicalize`] instead, so nothing carries the
//! prefix and a path made in one module still compares equal to one made in another.
//!
//! The same function also gets an answer where the OS shrugs at the path as a whole. macOS leaves
//! `dir/..` unresolved, and Linux's `realpath` calls a path missing as soon as one component of it
//! is, `missing/..` included, though both name a directory that is there. Those paths are walked a
//! component at a time.

use std::{
	io,
	path::{Component, Path, PathBuf},
};

/// [`std::fs::canonicalize`], without the verbatim prefix on Windows.
pub fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
	let path = path.as_ref();
	match std::fs::canonicalize(path) {
		Ok(resolved) => Ok(plain(resolved)),
		Err(error) => step_through(path).ok_or(error),
	}
}

/// Resolve a path one component at a time. Each part that exists is canonicalised before the next
/// one is added, so `..` takes away a real parent and a symlink is followed exactly where the OS
/// would have gone. A missing component is kept as written, which lets `a/missing/..` come back
/// out as `a`. The result only counts if it is there in the end; otherwise the path is missing
/// like the OS said. It is a plain path, without the verbatim prefix, like [`canonicalize`]'s.
fn step_through(path: &Path) -> Option<PathBuf> {
	let absolute = std::path::absolute(path).ok()?;
	let mut resolved = PathBuf::new();
	for component in absolute.components() {
		match component {
			Component::Prefix(_) | Component::RootDir => resolved.push(component.as_os_str()),
			Component::CurDir => {}
			Component::ParentDir => {
				resolved.pop();
			}
			Component::Normal(name) => {
				resolved.push(name);
				if let Ok(canon) = std::fs::canonicalize(&resolved) {
					resolved = canon;
				}
			}
		}
	}
	std::fs::canonicalize(&resolved).ok().map(plain)
}

/// The same, as a method, for chains that already end in a path.
pub trait CanonicalizeExt {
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

#[cfg(test)]
mod tests;

#[cfg(all(test, windows))]
mod windows_tests {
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
