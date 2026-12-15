//! The freeze guard: the crate's files against the hashes they were frozen with. The legacy
//! matrix game is frozen since 2026-12-15: nothing more is built on it, and its successor is
//! the `usmc` family under `crates/usmc/`. Every file under `src/` and `Cargo.toml` is held to
//! `frozen.sha256`; `REFINERY_UNFREEZE=1` rewrites it.

use std::{collections::BTreeMap, fs, path::Path};

use refinery_base::{Result, sha256_hex};

/// Why the crate is frozen, said by every failure.
const WHY: &str = "the legacy matrix game is frozen since 2026-12-15: nothing more is built on it, \
	and its successor is the `usmc` family under `crates/usmc/`.";

/// How to change the crate on purpose, said by every failure.
const HOW: &str = "to change the crate on purpose, run \
	`REFINERY_UNFREEZE=1 cargo test -p refinery-legacy-matrix-wargame --test frozen`: it rewrites \
	tests/frozen.sha256 to the crate as it now is, and its diff is the record of the change.";

/// The manifest as the crate now is: `Cargo.toml` and every file under `src/`.
fn manifest_now(root: &Path) -> Result<String> {
	let mut files = vec!["Cargo.toml".to_string()];
	let mut stack = vec!["src".to_string()];
	while let Some(dir) = stack.pop() {
		for entry in fs::read_dir(root.join(&dir))? {
			let entry = entry?;
			let name = format!("{dir}/{}", entry.file_name().to_string_lossy());
			if entry.file_type()?.is_dir() {
				stack.push(name);
			} else {
				files.push(name);
			}
		}
	}
	files.sort();
	let mut said = String::new();
	for name in &files {
		let hash = sha256_hex(&fs::read(root.join(name))?);
		said += &format!("{name}  {hash}\n");
	}
	Ok(said)
}

/// The manifest as `<path, hash>` pairs, for the diff the failure names files from.
fn as_pairs(manifest: &str) -> BTreeMap<&str, &str> {
	manifest
		.lines()
		.filter_map(|line| line.split_once("  "))
		.collect()
}

#[test]
fn the_crate_is_as_it_was_frozen() -> Result<()> {
	let root = Path::new(env!("CARGO_MANIFEST_DIR"));
	let manifest = root.join("tests").join("frozen.sha256");
	let now = manifest_now(root)?;
	if std::env::var_os("REFINERY_UNFREEZE").is_some_and(|value| value == "1") {
		fs::write(&manifest, &now)?;
		// The rewrite must be seen, so this run says so and stops; the next run passes.
		let note = "REFINERY_UNFREEZE=1: tests/frozen.sha256 was rewritten to the crate as it \
			now is; commit its diff beside the change, and run this test again without the \
			variable.";
		return Err(note.into());
	}
	let committed = fs::read_to_string(&manifest)?;
	let (old, fresh) = (as_pairs(&committed), as_pairs(&now));
	if old == fresh {
		return Ok(());
	}
	let mut said = format!("{WHY}\n");
	for (name, hash) in &fresh {
		if !old.contains_key(name) {
			said += &format!("added since the freeze:   {name}\n");
		} else if old.get(name) != Some(hash) {
			said += &format!("changed since the freeze: {name}\n");
		}
	}
	for name in old.keys() {
		if !fresh.contains_key(name) {
			said += &format!("gone since the freeze:    {name}\n");
		}
	}
	Err(format!("{said}\n{HOW}").into())
}
