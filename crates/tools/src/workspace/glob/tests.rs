use super::*;

#[test]
fn glob_matcher_handles_extensions_and_recursive_paths() {
	let ext = GlobMatcher::new("*.{rs,toml}").unwrap();
	assert!(ext.is_match("src/main.rs", "main.rs"));
	assert!(ext.is_match("Cargo.toml", "Cargo.toml"));
	assert!(!ext.is_match("README.md", "README.md"));

	let tree = GlobMatcher::new("src/**/*.rs").unwrap();
	assert!(tree.is_match("src/main.rs", "main.rs"));
	assert!(tree.is_match("src/tui/render.rs", "render.rs"));
	assert!(!tree.is_match("tests/foo.rs", "foo.rs"));

	assert!(GlobMatcher::new("*.{rs,toml").is_err());
}
