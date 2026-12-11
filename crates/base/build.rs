// Runtime-only captured-checkpoint helpers share this module; suppress build-script dead-code warnings.
#[allow(dead_code)]
#[path = "src/build_info/fingerprint.rs"]
mod fingerprint;

use std::{
	collections::BTreeSet,
	env, fs,
	path::{Path, PathBuf},
	process::Command,
};

fn git_head(package_root: &Path) -> Option<String> {
	let output = Command::new("git")
		.arg("-C")
		.arg(package_root)
		.args(["rev-parse", "HEAD"])
		.output()
		.ok()?;
	if !output.status.success() {
		return None;
	}
	let head = String::from_utf8(output.stdout).ok()?;
	let head = head.trim();
	(!head.is_empty()).then(|| head.to_string())
}

fn optional_string(value: Option<&str>) -> String {
	value.map_or_else(|| "None".to_string(), |value| format!("Some({value:?})"))
}

fn main() {
	// This script lives in the base crate and runs with the base crate's manifest; the package
	// it fingerprints and watches is the application, two levels above.
	let Some(manifest_dir) = env::var_os("CARGO_MANIFEST_DIR") else {
		panic!(
			"cargo did not tell this build script where the package is (CARGO_MANIFEST_DIR is \
			 unset). Build refinery with cargo rather than by calling rustc on it directly."
		);
	};
	let package_root = PathBuf::from(manifest_dir).join("../..");
	let mut rerun_paths = BTreeSet::from([
		package_root.join("Cargo.toml"),
		package_root.join("Cargo.lock"),
		package_root.join("crates/base/build.rs"),
		package_root.join("src"),
	]);

	let source = match fingerprint::fingerprint_package(&package_root) {
		Ok(report) => {
			rerun_paths.extend(report.rerun_paths.iter().cloned());
			Some((report.fingerprint, report.input_count))
		}
		Err(error) => {
			println!("cargo:warning=build source provenance is unavailable: {error}");
			None
		}
	};

	// Deliberately do not watch .git/HEAD or refs: a HEAD-only move must not rebuild the binary.
	for path in rerun_paths {
		println!("cargo:rerun-if-changed={}", path.display());
	}

	println!(
		"cargo:rustc-env=REFINERY_SOURCE_ROOT={}",
		package_root.display()
	);

	let head = git_head(&package_root);
	let (source_fingerprint, input_count) = source.unzip();
	let generated = format!(
		"pub const BUILD_HEAD: Option<&str> = {};\n\
		 pub const BUILD_SOURCE_FINGERPRINT: Option<&str> = {};\n\
		 pub const BUILD_INPUT_COUNT: Option<usize> = {};\n",
		optional_string(head.as_deref()),
		optional_string(source_fingerprint.as_deref()),
		input_count.map_or_else(|| "None".to_string(), |count| format!("Some({count})")),
	);
	let Some(out_dir) = env::var_os("OUT_DIR") else {
		panic!(
			"cargo did not tell this build script where to write its output (OUT_DIR is unset). \
			 Build refinery with cargo rather than by calling rustc on it directly."
		);
	};
	let out_dir = PathBuf::from(out_dir);
	if let Err(error) = fs::write(out_dir.join("build_provenance.rs"), generated) {
		panic!(
			"the build script could not write its provenance constants to {}: {error}. Check \
			 that the target directory is writable and has room, then build again.",
			out_dir.display()
		);
	}
}
