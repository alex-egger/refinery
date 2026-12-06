//! The `changes` layer: files changed in the last few days under the places the system puts
//! its own files, and every setuid or setgid file, flagged when its owner is not root or no
//! package owns it.
//!
//! The walk is read-only and bounded: the directories named by the action, caches that move
//! by themselves left out, and a cap on the entries visited so a slow disk cannot hold the
//! answer. Where the distribution's package list can be had through the fixed commands, the
//! ownership of a setuid file is checked against it; elsewhere that check is named as not
//! done, once, and no file is flagged for it.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use super::common::{Cmd, Layer, TABLE_ROWS, mtime, now};
use crate::loop_v1::tools::dates;

/// The directories the `changes` action walks: the system's own places, and nothing of a
/// home. `/bin`, `/sbin` and `/lib` are symlinks into `/usr` on the distributions of today,
/// so they are walked once.
const PLACES: &[&str] = &["/usr", "/etc", "/boot", "/opt"];

/// Where a setuid file is looked for: where a system keeps the programs that may become root.
const SETUID_PLACES: &[&str] = &["/usr", "/bin", "/sbin", "/usr/local", "/opt"];

/// How many entries one walk may visit before it stops and says so.
const WALK_CAP: usize = 400_000;

/// Path parts that are a cache which moves by itself, and not a change anyone made.
const CACHES: &[&str] = &["cache", "__pycache__", ".cache", "icon-cache", "mime"];

/// `pacman -Qlq`, the files every installed package carries, where this distribution keeps
/// such a list. The ownership of a setuid file is checked against it.
fn package_files_cmd() -> Cmd {
	Cmd::new(
		"pacman -Qlq (the packages' files)",
		"/usr/bin/pacman",
		&["-Qlq"],
		30,
	)
}

/// One bounded walk with a memory of the directories already seen, by their canonical form,
/// because two of the places may name one directory through a symlink. What to do with each
/// file is the caller's; the walk answers how many directories it visited and whether it
/// stopped at the cap.
fn walk(place: &str, mut on_file: impl FnMut(&Path, &std::fs::Metadata)) -> (usize, bool) {
	let mut visited: HashSet<PathBuf> = HashSet::new();
	let mut count = 0usize;
	let mut stack = vec![PathBuf::from(place)];
	while let Some(dir) = stack.pop() {
		// The canonical form is the memory: `/bin` and `/usr/bin` are one directory here.
		let Ok(dir) = crate::loop_v1::paths::canonicalize(&dir) else {
			continue;
		};
		if !visited.insert(dir.clone()) {
			continue;
		}
		count += 1;
		if count > WALK_CAP {
			return (count, true);
		}
		let Ok(entries) = std::fs::read_dir(&dir) else {
			continue;
		};
		for entry in entries.filter_map(Result::ok) {
			let Ok(meta) = entry.metadata() else {
				continue;
			};
			let path = entry.path();
			if meta.is_dir() {
				if !CACHES.iter().any(|part| {
					path.file_name().is_some_and(|name| {
						name.to_string_lossy().to_ascii_lowercase().contains(part)
					})
				}) {
					stack.push(path);
				}
				continue;
			}
			on_file(&path, &meta);
		}
	}
	(count, false)
}

/// A file's own path, as the filesystem resolves it: `/bin/x` shows as `/usr/bin/x`, so one
/// file reached by two names is one row.
fn resolved(path: &Path) -> String {
	crate::loop_v1::paths::canonicalize(path)
		.map(|path| path.display().to_string())
		.unwrap_or_else(|_| path.display().to_string())
}

/// The files changed since `since`, as rows newest first.
fn changed_since(place: &str, since: i64, layer: &mut Layer) -> usize {
	let mut rows: Vec<(i64, String)> = Vec::new();
	let (_, capped) = walk(place, |path, meta| {
		let time = mtime(meta);
		if time >= since {
			rows.push((
				time,
				format!(
					"changed {} · {} bytes · {}",
					resolved(path),
					meta.len(),
					dates::stamp(time)
				),
			));
		}
	});
	if capped {
		layer.gaps.push(format!(
			"the walk of {place} stopped after {WALK_CAP} entries; run `find {place} -mtime \
			 -N` by hand for the rest"
		));
	}
	rows.sort_by_key(|row| std::cmp::Reverse(row.0));
	layer.rows.extend(rows.iter().map(|(_, row)| row.clone()));
	rows.len()
}

/// Whether a file carries a setuid or setgid bit, where the platform shows a Unix mode.
#[cfg(unix)]
fn setuid_setgid(meta: &std::fs::Metadata) -> bool {
	use std::os::unix::fs::MetadataExt;
	meta.mode() & 0o6000 != 0
}

/// Nowhere on a platform without a Unix mode; the layer is Linux-only and never reaches here.
#[cfg(not(unix))]
fn setuid_setgid(_meta: &std::fs::Metadata) -> bool {
	false
}

/// The setuid and setgid rows: every one found, flagged when its owner is not root or when
/// the distribution's own list names no owner for it.
#[cfg_attr(not(unix), allow(unused_variables))]
fn setuid_rows(packages: Option<&BTreeSet<String>>, layer: &mut Layer) -> usize {
	let mut count = 0usize;
	let mut rows: Vec<String> = Vec::new();
	for place in SETUID_PLACES {
		let (_, capped) = walk(place, |path, meta| {
			if !setuid_setgid(meta) {
				return;
			}
			count += 1;
			#[cfg(unix)]
			let owner = {
				use std::os::unix::fs::MetadataExt;
				meta.uid()
			};
			#[cfg(not(unix))]
			let owner = 0;
			let owned = packages
				.map(|packages| packages.contains(&path.to_string_lossy().to_string()));
			if owner != 0 || owned == Some(false) {
				let why = if owner != 0 {
					"its owner is not root".to_string()
				} else {
					"no package owns it".to_string()
				};
				rows.push(format!("! setuid {} · {why}", resolved(path)));
			}
		});
		if capped {
			layer.gaps.push(format!(
				"the setuid walk of {place} stopped after {WALK_CAP} entries"
			));
		}
	}
	layer.rows.extend(rows);
	count
}

/// The layer's rows: the setuid flags first, then the changed files newest first.
pub(super) async fn read(days: u16) -> Layer {
	let mut layer = Layer::new("changes");
	let days = days.clamp(1, 30) as i64;
	let since = now() - days * 86_400;
	let mut counted = 0usize;
	for place in PLACES {
		counted += changed_since(place, since, &mut layer);
	}
	let packages = match super::common::run(&package_files_cmd()).await {
		answer if answer.ran => Some(read_package_files(&answer.text)),
		answer => {
			layer.gaps.push(format!(
				"{}; whether a package owns a setuid file was not checked, and \
				 `pacman -Qkk` would say it another way",
				answer.gap(&package_files_cmd())
			));
			None
		}
	};
	let setuid = setuid_rows(packages.as_ref(), &mut layer);
	// Flagged rows first; within the changed files, newest first.
	layer.rows.sort_by_key(|row| !row.starts_with("! "));
	layer.said = format!(
		"{counted} file(s) changed under the system's own places in {days} day(s), and \
		 {setuid} setuid or setgid file(s)"
	);
	layer.capped(TABLE_ROWS);
	layer
}

/// The files of every installed package, one path a line, as `pacman -Qlq` writes them.
pub(super) fn read_package_files(text: &str) -> BTreeSet<String> {
	text.lines()
		.map(str::trim)
		.filter(|line| line.starts_with('/'))
		.map(str::to_string)
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_packages_files_are_the_paths_their_lists_carry() {
		let listing =
			"sudo 1.9.16-2\n/usr/bin/sudo\n/usr/lib/libsudo.so\nbin 132-1\n/usr/bin/bash\n";
		let files = read_package_files(listing);
		assert!(files.contains("/usr/bin/sudo"));
		assert!(files.contains("/usr/lib/libsudo.so"));
		assert_eq!(files.len(), 3, "package header lines are not paths");
	}
}
