use super::*;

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
