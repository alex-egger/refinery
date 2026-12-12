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
		fs::write(package.join("src/system.md"), "embedded prompt\n").expect("embedded md");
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
	let error = fingerprint_package(&fixture.package).expect_err("symlink must be rejected");
	assert!(error.to_string().contains("src/linked.rs"));
	assert!(error.to_string().contains("symbolic links"));
}

#[test]
fn a_package_without_a_member_build_script_is_still_fingerprintable() {
	let id = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
	let root = std::env::temp_dir().join(format!(
		"refinery-fingerprint-plain-{}-{id}",
		std::process::id()
	));
	let package = root.join("package");
	fs::create_dir_all(package.join("src")).expect("fixture src");
	fs::write(
		package.join("Cargo.toml"),
		"[package]\nname = \"plain\"\nversion = \"0.1.0\"\n",
	)
	.expect("package manifest");
	fs::write(
		package.join("src/lib.rs"),
		"pub fn add_one(value: i32) -> i32 { value + 1 }\n",
	)
	.expect("Rust source");

	// A single-crate package has no `crates/base/build.rs`. Its source identity must still be
	// computable, or a worker in such a package can never present full verification evidence.
	let plain = fingerprint_package(&package)
		.expect("a package with no member build script must still fingerprint");
	assert!(plain.relative_inputs.contains(&"Cargo.toml".to_string()));
	assert!(plain.relative_inputs.contains(&"src/lib.rs".to_string()));

	// The build script stays covered whenever it exists: adding one changes the identity.
	fs::create_dir_all(package.join("crates/base")).expect("member dir");
	fs::write(package.join("crates/base/build.rs"), "fn main() {}\n").expect("build script");
	let with_script = fingerprint_package(&package).expect("fingerprint with build script");
	assert_ne!(plain.fingerprint, with_script.fingerprint);
	assert_eq!(with_script.input_count, plain.input_count + 1);

	let _ = fs::remove_dir_all(&root);
}
