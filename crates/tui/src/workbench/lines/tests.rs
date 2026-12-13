use super::super::Workbench;
use super::*;

#[test]
fn a_tab_is_named_after_its_first_prompt_unless_it_was_named() {
	assert_eq!(
		title_from_prompt("  Walk the permissions\nand the rest  "),
		"Walk the permissions"
	);
	assert_eq!(
		title_from_prompt("fix the failing test in the composer's tab handling"),
		"fix the failing test in…"
	);
	assert_eq!(title_from_prompt("\n\n"), "");
	assert_eq!(
		title_from_prompt("$ cargo test\nwhy does it fail?"),
		"cargo test"
	);
	assert_eq!(
		title_from_prompt(&"x".repeat(40)),
		"xxxxxxxxxxxxxxxxxxxxxxx…"
	);
	assert_eq!(TITLE_MAX_CHARS, 24);

	let mut wb = Workbench::new();
	let named = wb.create_tab(Some("research".to_string())).unwrap();
	let plain = wb.create_tab(None).unwrap();
	assert!(wb.title_from_prompt(plain, "list the tabs"));
	assert_eq!(wb.tabs()[2].title, "list the tabs");
	assert!(
		!wb.title_from_prompt(plain, "something else"),
		"once named, it stays"
	);
	assert_eq!(wb.tabs()[2].title, "list the tabs");
	assert!(
		!wb.title_from_prompt(named, "list the tabs"),
		"a name of its own is kept"
	);
	assert_eq!(wb.tabs()[1].title, "research");
	assert!(!wb.title_from_prompt(9999, "nowhere"));
}
