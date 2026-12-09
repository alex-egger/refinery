use super::*;
use serde_json::json;
use std::{
	ffi::OsStr,
	sync::atomic::{AtomicUsize, Ordering},
};

static TEST_DIR_SEQ: AtomicUsize = AtomicUsize::new(1);

fn test_dir() -> PathBuf {
	let dir = std::env::temp_dir().join(format!(
		"inspect-crate-metadata-{}-{}",
		std::process::id(),
		TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed)
	));
	let _ = fs::remove_dir_all(&dir);
	fs::create_dir_all(&dir).unwrap();
	dir
}

fn synthetic_entry(name: &str, version: &str, member: bool) -> CrateEntry {
	let root = PathBuf::from("/synthetic").join(format!("{name}-{version}"));
	CrateEntry {
		name: name.to_string(),
		lib_name: None,
		version: version.to_string(),
		root_dir: root.clone(),
		entry_src: root.join("src/lib.rs"),
		is_workspace_member: member,
	}
}

#[test]
fn exact_resolution_prefers_workspace_member_over_dependency_versions() {
	let mut member = synthetic_entry("shared-name", "0.1.0", true);
	member.lib_name = Some("shared_alias".to_string());
	let new_dep = synthetic_entry("shared-name", "9.0.0", false);
	let index = CargoMetaIndex {
		crates: vec![new_dep, member.clone()],
	};

	let by_name = resolve_crate(&index, "shared-name").unwrap();
	assert!(by_name.is_workspace_member);
	assert_eq!(by_name.version, "0.1.0");
	let by_alias = resolve_crate(&index, "SHARED_ALIAS").unwrap();
	assert!(by_alias.is_workspace_member);
	assert_eq!(by_alias.root_dir, member.root_dir);
}

#[test]
fn exact_resolution_is_deterministic_when_names_collide() {
	let older = synthetic_entry("dup", "1.0.0", false);
	let newer = synthetic_entry("dup", "2.0.0", false);
	let forward = CargoMetaIndex {
		crates: vec![older.clone(), newer.clone()],
	};
	let reverse = CargoMetaIndex {
		crates: vec![newer, older],
	};

	let a = resolve_crate(&forward, "dup").unwrap();
	let b = resolve_crate(&reverse, "dup").unwrap();
	assert_eq!(a.version, "1.0.0");
	assert_eq!(
		(a.version.as_str(), &a.root_dir),
		(b.version.as_str(), &b.root_dir)
	);
}

#[test]
fn cache_key_normalises_workspace_root_without_touching_cwd() {
	let root = test_dir();
	let nested = root.join("nested");
	fs::create_dir_all(&nested).unwrap();
	let cwd = std::env::current_dir().unwrap();

	let key = workspace_cache_key(&root);
	assert_eq!(key, root.canonicalize_plain().unwrap());
	assert_eq!(workspace_cache_key(&nested.join("..")), key);
	assert_eq!(workspace_cache_key(&root.join("missing").join("..")), key);
	let other = test_dir();
	assert_ne!(workspace_cache_key(&other), key);
	assert_eq!(std::env::current_dir().unwrap(), cwd);

	let _ = fs::remove_dir_all(&other);
	let _ = fs::remove_dir_all(&root);
}

#[test]
fn cargo_executable_falls_back_only_when_unconfigured() {
	assert_eq!(
		cargo_executable_from(Some(OsString::from("/tools/cargo"))),
		OsString::from("/tools/cargo")
	);
	assert_eq!(
		cargo_executable_from(Some(OsString::new())),
		OsString::from("cargo")
	);
	assert_eq!(cargo_executable_from(None), OsString::from("cargo"));
}

#[test]
fn metadata_command_is_root_scoped_offline_locked_and_host_filtered() {
	let root = Path::new("/synthetic/workspace");
	let cmd = cargo_metadata_command(root);

	assert_eq!(cmd.get_program(), configured_cargo().as_os_str());
	assert_eq!(cmd.get_current_dir(), Some(root));
	let mut expected = vec![
		OsStr::new("metadata"),
		OsStr::new("--format-version"),
		OsStr::new("1"),
		OsStr::new("--offline"),
		OsStr::new("--locked"),
	];
	// Without the host filter, `--offline` demands the sources of crates that are
	// only built for other platforms and that a host-only build never downloads.
	let triple = host_target_triple().expect("test runs on a supported host");
	expected.extend([OsStr::new("--filter-platform"), OsStr::new(&triple)]);
	let manifest = root.join("Cargo.toml");
	expected.extend([OsStr::new("--manifest-path"), manifest.as_os_str()]);
	let args: Vec<_> = cmd.get_args().collect();
	assert_eq!(args, expected);
}

#[test]
fn host_target_triple_is_well_formed() {
	let triple = host_target_triple().expect("test runs on a supported host");
	let parts: Vec<&str> = triple.split('-').collect();
	assert!(
		(3..=4).contains(&parts.len()) && parts.iter().all(|part| !part.is_empty()),
		"malformed triple {triple}"
	);
	assert_eq!(triple, triple.to_ascii_lowercase(), "triples are lowercase");
}

#[test]
fn metadata_error_stderr_is_bounded_and_keeps_tail() {
	let long = "x".repeat(MAX_STDERR_CHARS * 3);
	let bounded = bounded_stderr(format!("noise\n{long}\nlast error").as_bytes());
	assert!(bounded.starts_with("... [last"), "{bounded}");
	assert!(bounded.ends_with("last error"), "{bounded}");
	assert!(bounded.chars().count() < MAX_STDERR_CHARS * 2);
	assert_eq!(bounded_stderr(b"  short error\n"), "short error");
}

#[test]
fn parsing_prefers_workspace_member_for_colliding_packages() {
	let root = test_dir();
	let member_dir = root.join("member");
	let dep_dir = root.join("dep");
	for dir in [&member_dir, &dep_dir] {
		fs::create_dir_all(dir.join("src")).unwrap();
		fs::write(dir.join("src/lib.rs"), "").unwrap();
	}
	let package = |dir: &Path, id: &str| {
		json!({
			"id": id,
			"name": "dup",
			"version": "1.0.0",
			"manifest_path": dir.join("Cargo.toml"),
			"targets": [{
				"name": "dup",
				"kind": ["lib"],
				"src_path": dir.join("src/lib.rs"),
			}],
		})
	};
	let raw = json!({
		"packages": [package(&dep_dir, "dep 1.0.0"), package(&member_dir, "member 1.0.0")],
		"workspace_members": ["member 1.0.0"],
	});
	let bytes = serde_json::to_vec(&raw).unwrap();

	let index = parse_cargo_metadata(&bytes).unwrap();
	assert_eq!(index.crates.len(), 1);
	assert!(index.crates[0].is_workspace_member);
	assert_eq!(
		index.crates[0].root_dir,
		member_dir.canonicalize_plain().unwrap()
	);
	assert!(parse_cargo_metadata(b"not json").is_err());

	let _ = fs::remove_dir_all(&root);
}
