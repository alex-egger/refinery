use super::*;

fn scratch(name: &str) -> PathBuf {
	let dir = std::env::temp_dir().join(format!("paths-{name}-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	dir
}

#[test]
fn dotdot_through_a_missing_component_is_its_parent() {
	let root = scratch("missing");
	std::fs::create_dir_all(root.join("nested")).unwrap();
	let canon = root.canonicalize_plain().unwrap();
	assert_eq!(
		root.join("missing")
			.join("..")
			.canonicalize_plain()
			.unwrap(),
		canon
	);
	// The walk itself, whichever way the OS treats the whole path: macOS refuses `nested/..`
	// where Linux takes it, and both refuse `missing/..`.
	assert_eq!(
		step_through(&root.join("nested").join("..")),
		Some(canon.clone())
	);
	assert_eq!(step_through(&root.join("missing").join("..")), Some(canon));
	assert!(
		root.join("missing")
			.join("deeper")
			.canonicalize_plain()
			.is_err()
	);
}

#[test]
fn a_walked_path_is_the_one_the_os_gives_for_a_path_it_will_take() {
	let root = scratch("walk");
	std::fs::create_dir_all(root.join("a").join("b")).unwrap();
	let plain_path = root.join("a").join("b");
	// Both without the verbatim prefix, whichever way the OS writes a canonical path.
	assert_eq!(
		step_through(&plain_path),
		std::fs::canonicalize(&plain_path).ok().map(plain)
	);
	assert_eq!(
		root.join("a")
			.join("b")
			.join("..")
			.canonicalize_plain()
			.unwrap(),
		root.join("a").canonicalize_plain().unwrap()
	);
}

#[cfg(unix)]
#[test]
fn dotdot_after_a_symlink_leaves_where_the_link_pointed() {
	let root = scratch("symlink");
	std::fs::create_dir_all(root.join("real").join("dir")).unwrap();
	std::fs::create_dir_all(root.join("real").join("next")).unwrap();
	std::os::unix::fs::symlink(root.join("real").join("dir"), root.join("link")).unwrap();
	// `link/..` is where the link points from, not the folder holding the link.
	assert_eq!(
		root.join("link").join("..").canonicalize_plain().unwrap(),
		root.join("real").canonicalize_plain().unwrap()
	);
	assert_eq!(
		root.join("link")
			.join("..")
			.join("next")
			.canonicalize_plain()
			.unwrap(),
		root.join("real").join("next").canonicalize_plain().unwrap()
	);
}
