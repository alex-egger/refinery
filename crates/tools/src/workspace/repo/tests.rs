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

/// A degraded session keeps the workspace's answer (this crate is a repository) and loses the
/// features: the one gate that every consumer asks says no, and says why.
#[test]
fn a_degraded_session_loses_the_repository_backed_features_and_says_why() {
	let _cleared = ClearOnDrop;
	assert!(session_degraded().is_none());
	assert!(git_backed_features_available());

	let reason = "the convoy state could not be opened: test";
	degrade_session(reason.to_string());
	assert_eq!(session_degraded().as_deref(), Some(reason));
	// The workspace itself is still a repository; the features are what the session lost.
	assert!(workspace_is_git_repo());
	assert!(!git_backed_features_available());

	clear_degraded_for_tests();
	assert!(session_degraded().is_none());
	assert!(git_backed_features_available());
}

/// Puts the degraded state back, even when an assert above panicked, so tests run side by
/// side do not see each other's session.
struct ClearOnDrop;

impl Drop for ClearOnDrop {
	fn drop(&mut self) {
		clear_degraded_for_tests();
	}
}
