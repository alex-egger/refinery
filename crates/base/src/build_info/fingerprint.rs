//! Std-only package build-input discovery and deterministic FNV-1a fingerprinting.
//!
//! This file is compiled directly by both `build.rs` and the runtime. Keep it free of
//! crate dependencies and generated constants so the two implementations cannot drift.

use std::{
	borrow::Cow,
	collections::{BTreeMap, BTreeSet},
	fmt, fs, io,
	path::{Path, PathBuf},
};

const FNV1A64_OFFSET_BASIS: u64 = 0xcbf29ce484222325;
const FNV1A64_PRIME: u64 = 0x100000001b3;
const FINGERPRINT_DOMAIN: &[u8] = b"refinery/package-build-inputs/v1\0";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FingerprintError {
	message: String,
}

impl FingerprintError {
	fn new(path: &str, detail: impl fmt::Display) -> Self {
		Self {
			message: format!("{path}: {detail}"),
		}
	}
}

impl fmt::Display for FingerprintError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.message)
	}
}

impl std::error::Error for FingerprintError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FingerprintReport {
	pub fingerprint: String,
	pub input_count: usize,
	/// Sorted, slash-normalized relative labels. These are the only paths fed to FNV-1a.
	pub relative_inputs: Vec<String>,
	/// Files/directories Cargo should watch. Absolute paths here are never hashed.
	pub rerun_paths: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
struct BuildInput {
	absolute: PathBuf,
	relative: String,
}

#[derive(Debug, Clone, Copy)]
struct Fnv1a64(u64);

impl Fnv1a64 {
	fn new() -> Self {
		Self(FNV1A64_OFFSET_BASIS)
	}

	fn update(&mut self, bytes: &[u8]) {
		for byte in bytes {
			self.0 ^= u64::from(*byte);
			self.0 = self.0.wrapping_mul(FNV1A64_PRIME);
		}
	}

	fn finish(self) -> String {
		format!("fnv1a64:{:016x}", self.0)
	}
}

/// Shared byte framing for live-filesystem and captured-byte fingerprints.
/// Checkpoint provenance therefore uses the exact build/runtime hash algorithm.
struct FingerprintAccumulator {
	hash: Fnv1a64,
	input_count: usize,
}

impl FingerprintAccumulator {
	fn new() -> Self {
		let mut hash = Fnv1a64::new();
		hash.update(FINGERPRINT_DOMAIN);
		Self {
			hash,
			input_count: 0,
		}
	}

	fn add(&mut self, relative: &str, bytes: &[u8]) {
		self.hash.update(&(relative.len() as u64).to_le_bytes());
		self.hash.update(relative.as_bytes());
		self.hash.update(&(bytes.len() as u64).to_le_bytes());
		self.hash.update(bytes);
		self.input_count += 1;
	}

	fn finish(self) -> (String, usize) {
		(self.hash.finish(), self.input_count)
	}
}

fn io_error(path: &str, error: io::Error) -> FingerprintError {
	FingerprintError::new(path, error)
}

fn read_regular_file(path: &Path, relative: &str) -> Result<Vec<u8>, FingerprintError> {
	let metadata = fs::symlink_metadata(path).map_err(|e| io_error(relative, e))?;
	if metadata.file_type().is_symlink() {
		return Err(FingerprintError::new(
			relative,
			"symbolic links are not accepted as build inputs",
		));
	}
	if !metadata.is_file() {
		return Err(FingerprintError::new(
			relative,
			"build input is not a regular file",
		));
	}
	fs::read(path).map_err(|e| io_error(relative, e))
}

fn add_required(inputs: &mut Vec<BuildInput>, package_root: &Path, name: &str) {
	inputs.push(BuildInput {
		absolute: package_root.join(name),
		relative: name.to_string(),
	});
}

fn add_optional(
	inputs: &mut Vec<BuildInput>,
	package_root: &Path,
	name: &str,
) -> Result<(), FingerprintError> {
	let path = package_root.join(name);
	match fs::symlink_metadata(&path) {
		Ok(_) => add_required(inputs, package_root, name),
		Err(e) if e.kind() == io::ErrorKind::NotFound => {}
		Err(e) => return Err(io_error(name, e)),
	}
	Ok(())
}

fn excluded_source_directory(name: &str) -> bool {
	matches!(
		name,
		".git" | ".loop-worktrees" | ".env" | "docs" | "prompt" | "secrets" | "target"
	)
}

fn included_source_file(path: &Path) -> bool {
	let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
		return false;
	};
	if name.eq_ignore_ascii_case("README.md") || name.eq_ignore_ascii_case("prompt.md") {
		return false;
	}
	// `include_str!` and `include_bytes!` can reference any extension. Hash unknown
	// source assets conservatively rather than risking a false `source_matches=true`.
	true
}

fn slash_label(relative: &Path) -> Result<String, FingerprintError> {
	let mut components = Vec::new();
	for component in relative.components() {
		let text = component.as_os_str().to_str().ok_or_else(|| {
			FingerprintError::new("src", "build-input path is not valid UTF-8")
		})?;
		components.push(text);
	}
	Ok(components.join("/"))
}

fn walk_source(
	package_root: &Path,
	relative: &Path,
	inputs: &mut Vec<BuildInput>,
) -> Result<(), FingerprintError> {
	let absolute = package_root.join(relative);
	let label = slash_label(relative)?;
	let metadata = fs::symlink_metadata(&absolute).map_err(|e| io_error(&label, e))?;
	if metadata.file_type().is_symlink() {
		return Err(FingerprintError::new(
			&label,
			"symbolic links are not accepted in src",
		));
	}
	if !metadata.is_dir() {
		return Err(FingerprintError::new(&label, "src is not a directory"));
	}

	let entries = fs::read_dir(&absolute).map_err(|e| io_error(&label, e))?;
	for entry in entries {
		let entry = entry.map_err(|e| io_error(&label, e))?;
		let name = entry.file_name().into_string().map_err(|_| {
			FingerprintError::new(&label, "build-input file name is not valid UTF-8")
		})?;
		let child_relative = relative.join(&name);
		let child_label = slash_label(&child_relative)?;
		let file_type = entry.file_type().map_err(|e| io_error(&child_label, e))?;
		if file_type.is_symlink() {
			return Err(FingerprintError::new(
				&child_label,
				"symbolic links are not accepted in src",
			));
		}
		if file_type.is_dir() {
			if !excluded_source_directory(&name) {
				walk_source(package_root, &child_relative, inputs)?;
			}
			continue;
		}
		if !included_source_file(&child_relative) {
			continue;
		}
		if !file_type.is_file() {
			return Err(FingerprintError::new(
				&child_label,
				"build input is not a regular file",
			));
		}
		inputs.push(BuildInput {
			absolute: entry.path(),
			relative: child_label,
		});
	}
	Ok(())
}

fn manifest_declares_workspace(text: &str) -> bool {
	text.lines().any(|line| {
		let without_comment = line.split('#').next().unwrap_or_default().trim();
		without_comment
			.chars()
			.filter(|c| !c.is_whitespace())
			.eq("[workspace]".chars())
	})
}

fn ancestor_label(depth: usize, name: &str) -> String {
	format!("{}{}", "../".repeat(depth), name)
}

/// Find the closest ancestor manifest with an explicit `[workspace]` table. Reading unrelated
/// ancestor manifests is discovery only; their bytes are not hashed unless one declares a workspace.
fn nearest_workspace(
	package_root: &Path,
) -> Result<Option<(PathBuf, usize)>, FingerprintError> {
	for (index, ancestor) in package_root.ancestors().skip(1).enumerate() {
		let depth = index + 1;
		let manifest = ancestor.join("Cargo.toml");
		let label = ancestor_label(depth, "Cargo.toml");
		let metadata = match fs::symlink_metadata(&manifest) {
			Ok(metadata) => metadata,
			Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
			Err(e) => return Err(io_error(&label, e)),
		};
		if metadata.file_type().is_symlink() {
			return Err(FingerprintError::new(
				&label,
				"symbolic links are not accepted for ancestor manifests",
			));
		}
		if !metadata.is_file() {
			continue;
		}
		let text = fs::read_to_string(&manifest).map_err(|e| io_error(&label, e))?;
		if manifest_declares_workspace(&text) {
			return Ok(Some((ancestor.to_path_buf(), depth)));
		}
	}
	Ok(None)
}

/// Every workspace member, as the folder's name, in sorted order. The rule that says what a
/// member is: a folder under `crates/` with a `src`.
fn workspace_member_folders(package_root: &Path) -> Vec<String> {
	let mut members: Vec<String> = Vec::new();
	let Ok(entries) = fs::read_dir(package_root.join("crates")) else {
		return members;
	};
	for entry in entries.flatten() {
		let name = entry.file_name().to_string_lossy().into_owned();
		if entry.file_type().map(|t| t.is_dir()).unwrap_or(false)
			&& package_root.join("crates").join(&name).join("src").is_dir()
		{
			members.push(name);
		}
	}
	members.sort();
	members
}

/// Every workspace member's `src`, as package-relative labels, in sorted order: `src` of
/// `crates/base`, then any further `crates/*`.
fn workspace_member_srcs(package_root: &Path) -> Vec<String> {
	workspace_member_folders(package_root)
		.into_iter()
		.map(|name| format!("crates/{name}/src"))
		.collect()
}

/// Every workspace member's manifest, as package-relative labels, under the same rule that
/// names a member: a folder under `crates/` with a `src`. A crate's dependencies are declared
/// there now, so a change there changes the build.
fn workspace_member_manifests(package_root: &Path) -> Vec<String> {
	workspace_member_folders(package_root)
		.into_iter()
		.map(|name| format!("crates/{name}/Cargo.toml"))
		.collect()
}

/// Hash the package's build inputs in stable relative-path order. No absolute path, timestamp,
/// Git metadata, excluded documentation, credential, or operator prompt content is hashed.
pub fn fingerprint_package(
	package_root: &Path,
) -> Result<FingerprintReport, FingerprintError> {
	let mut inputs = Vec::new();
	add_required(&mut inputs, package_root, "Cargo.toml");
	add_required(&mut inputs, package_root, "crates/base/build.rs");
	add_optional(&mut inputs, package_root, "Cargo.lock")?;
	walk_source(package_root, Path::new("src"), &mut inputs)?;
	let member_srcs = workspace_member_srcs(package_root);
	for relative in &member_srcs {
		walk_source(package_root, Path::new(relative), &mut inputs)?;
	}
	let member_manifests = workspace_member_manifests(package_root);
	for relative in &member_manifests {
		add_optional(&mut inputs, package_root, relative)?;
	}

	let mut rerun_paths = BTreeSet::new();
	rerun_paths.insert(package_root.join("src"));
	rerun_paths.insert(package_root.join("Cargo.lock"));
	for relative in &member_srcs {
		rerun_paths.insert(package_root.join(relative));
	}
	for relative in &member_manifests {
		rerun_paths.insert(package_root.join(relative));
	}
	if let Some((workspace_root, depth)) = nearest_workspace(package_root)? {
		inputs.push(BuildInput {
			absolute: workspace_root.join("Cargo.toml"),
			relative: ancestor_label(depth, "Cargo.toml"),
		});
		let workspace_lock = workspace_root.join("Cargo.lock");
		match fs::symlink_metadata(&workspace_lock) {
			Ok(_) => inputs.push(BuildInput {
				absolute: workspace_lock.clone(),
				relative: ancestor_label(depth, "Cargo.lock"),
			}),
			Err(e) if e.kind() == io::ErrorKind::NotFound => {}
			Err(e) => return Err(io_error(&ancestor_label(depth, "Cargo.lock"), e)),
		}
		rerun_paths.insert(workspace_root.join("Cargo.toml"));
		rerun_paths.insert(workspace_lock);
	}

	inputs.sort_by(|a, b| a.relative.cmp(&b.relative));
	inputs.dedup_by(|a, b| a.relative == b.relative);
	let mut hash = FingerprintAccumulator::new();
	let mut relative_inputs = Vec::with_capacity(inputs.len());
	for input in &inputs {
		let bytes = read_regular_file(&input.absolute, &input.relative)?;
		hash.add(&input.relative, &bytes);
		relative_inputs.push(input.relative.clone());
		rerun_paths.insert(input.absolute.clone());
	}
	let (fingerprint, input_count) = hash.finish();

	Ok(FingerprintReport {
		fingerprint,
		input_count,
		relative_inputs,
		rerun_paths: rerun_paths.into_iter().collect(),
	})
}

fn included_captured_source_path(relative: &str) -> bool {
	let path = Path::new(relative);
	let mut components = path.components();
	let starts_a_member_source = match components.next().map(|part| part.as_os_str()) {
		Some(src) if src == "src" => true,
		Some(crates) if crates == "crates" => {
			components.next().is_some()
				&& components
					.next()
					.is_some_and(|part| part.as_os_str() == "src")
		}
		_ => false,
	};
	if !starts_a_member_source {
		return false;
	}
	let is_excluded = path.parent().is_some_and(|parent| {
		parent.components().skip(1).any(|part| {
			part.as_os_str()
				.to_str()
				.is_some_and(excluded_source_directory)
		})
	});
	!is_excluded && included_source_file(path)
}

/// Fingerprint package-local build inputs from bytes already captured by a checkpoint.
/// No package-local directory walk or file read is repeated. The nearest ancestor workspace
/// manifest/lock, when present, is read once for provenance only; those ancestor files are not
/// captured by a workspace checkpoint and are never restored outside the workspace.
pub fn fingerprint_captured_package<'a, I>(
	package_root: &Path,
	captured: I,
) -> Result<FingerprintReport, FingerprintError>
where
	I: IntoIterator<Item = (&'a str, &'a [u8])>,
{
	let captured: BTreeMap<&str, &[u8]> = captured.into_iter().collect();
	let mut inputs: Vec<(String, Cow<'a, [u8]>)> = Vec::new();
	for name in ["Cargo.toml", "crates/base/build.rs"] {
		let bytes = captured.get(name).ok_or_else(|| {
			FingerprintError::new(name, "required build input is missing from captured bytes")
		})?;
		inputs.push((name.to_string(), Cow::Borrowed(*bytes)));
	}
	if let Some(bytes) = captured.get("Cargo.lock") {
		inputs.push(("Cargo.lock".to_string(), Cow::Borrowed(*bytes)));
	}
	for relative in workspace_member_manifests(package_root) {
		if let Some(bytes) = captured.get(relative.as_str()) {
			inputs.push((relative, Cow::Borrowed(*bytes)));
		}
	}
	for (relative, bytes) in &captured {
		if included_captured_source_path(relative) {
			inputs.push(((*relative).to_string(), Cow::Borrowed(*bytes)));
		}
	}

	let mut rerun_paths =
		BTreeSet::from([package_root.join("src"), package_root.join("Cargo.lock")]);
	for relative in workspace_member_srcs(package_root) {
		rerun_paths.insert(package_root.join(relative));
	}
	for relative in workspace_member_manifests(package_root) {
		rerun_paths.insert(package_root.join(relative));
	}
	if let Some((workspace_root, depth)) = nearest_workspace(package_root)? {
		for name in ["Cargo.toml", "Cargo.lock"] {
			let absolute = workspace_root.join(name);
			let relative = ancestor_label(depth, name);
			match fs::symlink_metadata(&absolute) {
				Ok(_) if name == "Cargo.toml" => {
					let bytes = read_regular_file(&absolute, &relative)?;
					inputs.push((relative, Cow::Owned(bytes)));
				}
				Ok(_) => {
					let bytes = read_regular_file(&absolute, &relative)?;
					inputs.push((relative, Cow::Owned(bytes)));
				}
				Err(e) if e.kind() == io::ErrorKind::NotFound && name == "Cargo.lock" => {}
				Err(e) => return Err(io_error(&relative, e)),
			}
			rerun_paths.insert(absolute);
		}
	}

	inputs.sort_by(|a, b| a.0.cmp(&b.0));
	inputs.dedup_by(|a, b| a.0 == b.0);
	let mut hash = FingerprintAccumulator::new();
	let mut relative_inputs = Vec::with_capacity(inputs.len());
	for (relative, bytes) in inputs {
		hash.add(&relative, &bytes);
		relative_inputs.push(relative);
	}
	let (fingerprint, input_count) = hash.finish();
	Ok(FingerprintReport {
		fingerprint,
		input_count,
		relative_inputs,
		rerun_paths: rerun_paths.into_iter().collect(),
	})
}

#[cfg(test)]
mod tests {
	use std::sync::atomic::{AtomicUsize, Ordering};

	use super::*;

	static NEXT_FIXTURE: AtomicUsize = AtomicUsize::new(0);

	struct Fixture {
		root: PathBuf,
		package: PathBuf,
	}

	impl Fixture {
		fn new() -> Self {
			let id = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
			let root = std::env::temp_dir()
				.join(format!("refinery-fingerprint-{}-{id}", std::process::id()));
			let package = root.join("package");
			fs::create_dir_all(package.join("src/nested")).expect("fixture src");
			fs::write(
				root.join("Cargo.toml"),
				"[workspace]\nmembers = [\"package\"]\n",
			)
			.expect("workspace manifest");
			fs::write(root.join("Cargo.lock"), "# workspace lock\n").expect("workspace lock");
			fs::write(
				package.join("Cargo.toml"),
				"[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
			)
			.expect("package manifest");
			fs::write(package.join("Cargo.lock"), "# package lock\n").expect("package lock");
			fs::create_dir_all(package.join("crates/base/src")).expect("member src");
			fs::write(package.join("crates/base/build.rs"), "fn main() {}\n")
				.expect("build script");
			fs::write(
				package.join("crates/base/Cargo.toml"),
				"[package]\nname = \"fixture-base\"\nversion = \"0.1.0\"\n",
			)
			.expect("member manifest");
			fs::write(
				package.join("src/lib.rs"),
				"pub static PROMPT: &str = include_str!(\"system.md\");\n",
			)
			.expect("Rust source");
			fs::write(
				package.join("crates/base/src/member.rs"),
				"pub const MEMBER: u8 = 1;\n",
			)
			.expect("member source");
			fs::write(package.join("src/system.md"), "embedded prompt\n")
				.expect("embedded md");
			fs::write(
				package.join("src/nested/other.txt"),
				"embedded source data\n",
			)
			.expect("embedded source data");
			Self { root, package }
		}

		fn write(&self, relative: &str, contents: &str) {
			let path = self.package.join(relative);
			if let Some(parent) = path.parent() {
				fs::create_dir_all(parent).expect("fixture parent");
			}
			fs::write(path, contents).expect("fixture write");
		}

		fn report(&self) -> FingerprintReport {
			fingerprint_package(&self.package).expect("fingerprint fixture")
		}
	}

	impl Drop for Fixture {
		fn drop(&mut self) {
			let _ = fs::remove_dir_all(&self.root);
		}
	}

	#[test]
	fn input_order_and_digest_are_deterministic() {
		let fixture = Fixture::new();
		fixture.write("src/z.rs", "pub const Z: u8 = 1;\n");
		fixture.write("src/a.rs", "pub const A: u8 = 1;\n");
		let first = fixture.report();
		let second = fixture.report();
		assert_eq!(first, second);
		assert!(first.relative_inputs.is_sorted());
		assert!(first.relative_inputs.contains(&"../Cargo.toml".to_string()));
		assert!(first.relative_inputs.contains(&"src/system.md".to_string()));
		assert!(
			first
				.relative_inputs
				.contains(&"src/nested/other.txt".to_string())
		);
	}

	#[test]
	fn docs_prompt_secrets_and_metadata_changes_do_not_change_fingerprint() {
		let fixture = Fixture::new();
		let before = fixture.report();
		for (path, contents) in [
			("docs/guide.md", "documentation changed\n"),
			("README.md", "readme changed\n"),
			("prompt.txt", "operator prompt changed\n"),
			(".env.toml", "token = \"must-not-be-hashed\"\n"),
			(
				"secrets/key.rs",
				"pub const KEY: &str = \"must-not-be-hashed\";\n",
			),
			("target/generated.rs", "build output\n"),
			(".git/HEAD", "ref: refs/heads/not-an-input\n"),
			(".loop-worktrees/worker/src/lib.rs", "worker output\n"),
		] {
			fixture.write(path, contents);
		}
		let after = fixture.report();
		assert_eq!(before.fingerprint, after.fingerprint);
		assert_eq!(before.input_count, after.input_count);
		assert_eq!(before.relative_inputs, after.relative_inputs);
	}

	#[test]
	fn source_assets_manifest_and_build_script_changes_change_fingerprint() {
		let fixture = Fixture::new();
		let original = fixture.report();

		fixture.write("src/lib.rs", "pub const CHANGED: bool = true;\n");
		let rust = fixture.report();
		assert_ne!(original.fingerprint, rust.fingerprint);

		fixture.write("src/system.md", "embedded prompt changed\n");
		let markdown = fixture.report();
		assert_ne!(rust.fingerprint, markdown.fingerprint);

		fixture.write("src/nested/other.txt", "embedded data changed\n");
		let other_asset = fixture.report();
		assert_ne!(markdown.fingerprint, other_asset.fingerprint);

		fixture.write(
			"Cargo.toml",
			"[package]\nname = \"fixture\"\nversion = \"0.2.0\"\n",
		);
		let manifest = fixture.report();
		assert_ne!(other_asset.fingerprint, manifest.fingerprint);

		fixture.write(
			"crates/base/build.rs",
			"fn main() { println!(\"changed\"); }\n",
		);
		let build_script = fixture.report();
		assert_ne!(manifest.fingerprint, build_script.fingerprint);
	}

	#[test]
	fn a_file_under_a_members_src_is_counted() {
		let fixture = Fixture::new();
		let before = fixture.report();
		assert!(
			before
				.relative_inputs
				.contains(&"crates/base/src/member.rs".to_string())
		);
		fixture.write("crates/base/src/member.rs", "pub const MEMBER: u8 = 2;\n");
		let after = fixture.report();
		assert_ne!(before.fingerprint, after.fingerprint);
		assert_eq!(before.input_count, after.input_count);

		fixture.write("crates/base/src/extra.rs", "pub const EXTRA: u8 = 3;\n");
		let with_extra = fixture.report();
		assert_eq!(with_extra.input_count, after.input_count + 1);
	}

	#[test]
	fn a_members_manifest_change_changes_the_fingerprint() {
		let fixture = Fixture::new();
		let before = fixture.report();
		assert!(
			before
				.relative_inputs
				.contains(&"crates/base/Cargo.toml".to_string())
		);
		fixture.write(
			"crates/base/Cargo.toml",
			"[package]\nname = \"fixture-base\"\nversion = \"0.2.0\"\n",
		);
		let after = fixture.report();
		assert_ne!(before.fingerprint, after.fingerprint);
		assert_eq!(before.input_count, after.input_count);
	}

	#[test]
	fn captured_and_live_fingerprints_cover_the_same_source_assets() {
		let fixture = Fixture::new();
		fixture.write("src/nested/data.bin", "binary\0asset\n");
		let live = fixture.report();
		let captured: BTreeMap<String, Vec<u8>> = live
			.relative_inputs
			.iter()
			.filter(|relative| !relative.starts_with("../"))
			.map(|relative| {
				let bytes =
					fs::read(fixture.package.join(relative)).expect("captured source asset");
				(relative.clone(), bytes)
			})
			.collect();
		let from_captured = fingerprint_captured_package(
			&fixture.package,
			captured
				.iter()
				.map(|(relative, bytes)| (relative.as_str(), bytes.as_slice())),
		)
		.expect("captured fingerprint");

		assert_eq!(live.fingerprint, from_captured.fingerprint);
		assert_eq!(live.input_count, from_captured.input_count);
		assert_eq!(live.relative_inputs, from_captured.relative_inputs);
	}

	#[test]
	fn hashed_paths_are_relative_and_exclude_sensitive_inputs() {
		let fixture = Fixture::new();
		fixture.write("src/secrets/hidden.rs", "secret source\n");
		fixture.write("src/docs/README.md", "documentation\n");
		fixture.write("src/prompt.md", "not embedded\n");
		let report = fixture.report();
		for path in &report.relative_inputs {
			assert!(!Path::new(path).is_absolute(), "absolute input: {path}");
			assert!(!path.contains('\\'), "non-normalized input: {path}");
			assert!(!path.contains(".env"), "credential input: {path}");
			assert!(!path.contains("secrets"), "secret input: {path}");
			assert!(!path.contains("target"), "build output input: {path}");
			assert!(!path.contains(".git"), "Git input: {path}");
			assert!(!path.contains("README"), "documentation input: {path}");
			assert!(!path.contains("prompt.txt"), "prompt input: {path}");
		}
		let root_text = fixture.root.to_string_lossy();
		assert!(
			report
				.relative_inputs
				.iter()
				.all(|path| !path.contains(root_text.as_ref()))
		);
	}

	#[cfg(unix)]
	#[test]
	fn symlinked_source_is_an_explicit_error_not_a_match() {
		use std::os::unix::fs::symlink;

		let fixture = Fixture::new();
		fixture.write("outside.rs", "pub const OUTSIDE: bool = true;\n");
		symlink(
			fixture.package.join("outside.rs"),
			fixture.package.join("src/linked.rs"),
		)
		.expect("source symlink");
		let error =
			fingerprint_package(&fixture.package).expect_err("symlink must be rejected");
		assert!(error.to_string().contains("src/linked.rs"));
		assert!(error.to_string().contains("symbolic links"));
	}
}
