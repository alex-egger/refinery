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

#[cfg(unix)]
#[test]
fn a_link_out_of_the_workspace_is_not_followed() {
	// Making a link needs privileges on Windows that a test runner does not have.
	let here = std::env::temp_dir().join(format!("refinery-link-{}", std::process::id()));
	let there = std::env::temp_dir().join(format!("refinery-outside-{}", std::process::id()));
	let _ = fs::remove_dir_all(&here);
	let _ = fs::remove_dir_all(&there);
	fs::create_dir_all(here.join("docs")).unwrap();
	fs::create_dir_all(&there).unwrap();
	fs::write(there.join("secret.md"), "not for a prompt").unwrap();
	std::os::unix::fs::symlink(there.join("secret.md"), here.join("docs/link.md")).unwrap();

	let mut budget = TOTAL_CAP;
	let said = attach(&here, "docs/link.md", &mut budget);
	let _ = fs::remove_dir_all(&here);
	let _ = fs::remove_dir_all(&there);
	assert!(said.contains("outside the workspace"), "{said}");
	assert!(!said.contains("not for a prompt"), "{said}");
}

#[test]
fn a_prompt_that_starts_with_a_dollar_and_a_space_is_a_command() {
	assert_eq!(
		split_own_shell("$ cargo test\nwhy does it fail?  "),
		Some(("cargo test".to_string(), "why does it fail?".to_string()))
	);
	assert_eq!(
		split_own_shell("$ ls   "),
		Some(("ls".to_string(), String::new()))
	);
	assert!(
		split_own_shell("  $ ls").is_none(),
		"it has to be the first thing typed"
	);
	assert!(split_own_shell("$100 is a lot").is_none());
	assert!(split_own_shell("$ ").is_none());
	assert!(split_own_shell("costs $5\n$ ls").is_none());
}

#[test]
fn expansion_names_what_it_cannot_read_and_brings_the_rest() {
	let root = std::env::temp_dir().join(format!("refinery-expand-{}", std::process::id()));
	let _ = fs::remove_dir_all(&root);
	fs::create_dir_all(root.join("docs")).unwrap();
	fs::write(root.join("small.rs"), "fn a() {}\nfn b() {}\n").unwrap();
	fs::write(root.join("blob.bin"), [7u8, 0, 9]).unwrap();
	fs::write(root.join("docs/one.md"), "# one").unwrap();

	let mut budget = TOTAL_CAP;
	let small = attach_file(&root.join("small.rs"), "small.rs", &mut budget);
	assert!(small.starts_with(
		"@small.rs — 2 lines:\n--- begin small.rs ---\nfn a() {}\nfn b() {}\n--- end small.rs ---"
	));
	assert!(attach(&root, "blob.bin", &mut budget).contains("a binary file of 3 bytes"));
	assert!(attach(&root, "nope.rs", &mut budget).contains("not found in the workspace"));
	assert!(attach(&root, "docs", &mut budget).starts_with("@docs — a directory: one.md"));
	assert!(attach(&root, "../elsewhere", &mut budget).contains("relative to the workspace"));
	// A key stays out of a prompt, and a committed template of one does not.
	fs::write(root.join(".env.toml"), "personal = \"sk-not-a-real-key\"\n").unwrap();
	let kept = attach(&root, ".env.toml", &mut budget);
	assert!(kept.contains("holds credentials"), "{kept}");
	assert!(!kept.contains("sk-not"), "{kept}");
	fs::write(root.join(".env.example"), "personal = \"sk-your-key\"\n").unwrap();
	assert!(attach(&root, ".env.example", &mut budget).starts_with("@.env.example — 1 line:"));

	let mut tiny = 4;
	assert!(attach_file(&root.join("small.rs"), "small.rs", &mut tiny).contains("too much"));
	let _ = fs::remove_dir_all(&root);
}

#[test]
fn shell_runs_come_in_front_of_the_next_prompt() {
	assert_eq!(shell_preamble(&[]), "");
	let preamble = shell_preamble(&["$ ls\nexit status: 0".to_string()]);
	assert!(preamble.starts_with("Before this prompt I ran these commands"));
	assert!(preamble.ends_with("$ ls\nexit status: 0\n\n"));
}
