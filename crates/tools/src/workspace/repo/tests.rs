use super::*;

#[test]
fn a_plain_directory_is_not_a_repository_and_this_crate_is() {
	let plain = std::env::temp_dir().join(format!("refinery-not-git-{}", std::process::id()));
	fs::create_dir_all(&plain).unwrap();
	assert!(!is_git_repo(&plain));
	let _ = fs::remove_dir_all(&plain);
	assert!(is_git_repo(&super::super::WORKSPACE_ROOT));
	assert!(workspace_is_git_repo());
}
