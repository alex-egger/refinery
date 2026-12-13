use super::*;

fn entry(path: &str, dir: bool) -> PathEntry {
	PathEntry {
		path: path.to_string(),
		dir,
	}
}

fn index(paths: &[(&str, bool)]) -> PathIndex {
	PathIndex {
		entries: paths.iter().map(|(path, dir)| entry(path, *dir)).collect(),
	}
}

#[test]
fn mentions_are_at_the_start_of_a_word_and_each_once() {
	assert_eq!(
		mentions("why does @src/turn.rs fail after @docs/ and @src/turn.rs? (see @x)"),
		vec![
			"src/turn.rs".to_string(),
			"docs/".to_string(),
			"x".to_string()
		]
	);
	assert!(mentions("mail me at a@b.com, or @@nope").is_empty());
	assert!(mentions("@").is_empty());
}

#[test]
fn completion_starts_in_the_directory_named_and_then_anywhere() {
	let index = index(&[
		("docs", true),
		("src", true),
		("src/turn.rs", false),
		("src/tui", true),
		("src/tui/chrome.rs", false),
		("vendor_x.md", false),
	]);
	let paths = |query: &str| {
		index
			.complete(query, 8)
			.into_iter()
			.map(|entry| entry.path)
			.collect::<Vec<_>>()
	};
	assert_eq!(paths(""), ["docs", "src", "vendor_x.md"]);
	assert_eq!(paths("src/"), ["src/tui", "src/turn.rs"]);
	assert_eq!(paths("src/t"), ["src/tui", "src/turn.rs"]);
	assert_eq!(paths("sr"), ["src"]);
	assert_eq!(paths("chrome"), ["src/tui/chrome.rs"]);
	assert_eq!(paths("CHROME"), ["src/tui/chrome.rs"]);
	assert!(paths("src/nothing/").is_empty());
	assert_eq!(index.complete("", 1).len(), 1);
}

#[test]
fn the_walk_skips_what_a_build_made_and_the_hidden() {
	let root = std::env::temp_dir().join(format!("refinery-walk-{}", std::process::id()));
	let _ = fs::remove_dir_all(&root);
	fs::create_dir_all(root.join("src/deep")).unwrap();
	fs::create_dir_all(root.join("target/debug")).unwrap();
	fs::create_dir_all(root.join(".git")).unwrap();
	fs::create_dir_all(root.join("node_modules/x")).unwrap();
	fs::write(root.join("README.md"), "hi").unwrap();
	fs::write(root.join("src/deep/main.rs"), "fn main() {}").unwrap();
	fs::write(root.join("target/debug/bin"), [0u8]).unwrap();

	let walked = PathIndex::walk(&root);
	let found: Vec<_> = walked
		.entries
		.iter()
		.map(|entry| (entry.path.as_str(), entry.dir))
		.collect();
	let _ = fs::remove_dir_all(&root);
	assert_eq!(
		found,
		vec![
			("src", true),
			("README.md", false),
			("src/deep", true),
			("src/deep/main.rs", false)
		]
	);
}
