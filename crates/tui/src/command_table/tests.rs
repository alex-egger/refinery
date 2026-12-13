use super::*;

#[test]
fn every_name_and_alias_is_unique() {
	let mut seen = std::collections::BTreeSet::new();
	for spec in COMMANDS {
		for spelling in spec.spellings() {
			assert!(
				seen.insert(spelling),
				"`{spelling}` is spelled by two commands"
			);
		}
		for verb in spec.ex {
			assert!(seen.insert(verb), "ex verb `{verb}` is claimed twice");
		}
	}
}

#[test]
fn every_spelling_reaches_its_command() {
	for spec in COMMANDS {
		for spelling in spec.spellings() {
			assert_eq!(lookup(spelling).map(|found| found.name), Some(spec.name));
		}
		for verb in spec.ex {
			assert_eq!(lookup_ex(verb).map(|found| found.name), Some(spec.name));
		}
	}
}

#[test]
fn a_prefix_finds_what_starts_with_it_and_a_typo_finds_its_neighbour() {
	let found = search("/tab");
	assert_eq!(found.first().map(|spec| spec.name), Some("/tab"));
	assert!(found.iter().any(|spec| spec.name == "/tabnew"));

	let close = suggest("/verfy");
	assert!(
		close.iter().any(|spec| spec.name == "/verify"),
		"a transposition should still find it: {close:?}"
	);
	assert!(suggest("/zzzzzz").iter().all(|spec| spec.name != "/verify"));
}

#[test]
fn a_summary_word_finds_the_command_that_says_it() {
	let found = search("clipboard");
	assert!(found.iter().any(|spec| spec.name == "/paste"), "{found:?}");
}
