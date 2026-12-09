use super::*;
use crate::memory::{Kind, Scope};

fn note(text: &str) -> Note {
	Note {
		id: 12,
		scope: Scope::Workspace,
		kind: Kind::Decision,
		text: text.to_string(),
		origin: "the user said".to_string(),
		updated_at: "2026-12-04T18:03:11Z".to_string(),
		recalled: 3,
	}
}

#[test]
fn a_note_is_shown_by_its_first_line_cut_short() {
	assert_eq!(
		first_line("  the ledger   lives\nin one file  ", 40),
		"the ledger lives"
	);
	assert_eq!(first_line("   ", 10), "");
	let long = "x".repeat(SHOWN + 20);
	let cut = first_line(&long, SHOWN);
	assert_eq!(cut.chars().count(), SHOWN);
	assert!(cut.ends_with('…'));
}

#[test]
fn a_note_line_names_its_number_kind_words_and_origin() {
	let line = note_line(&note("deploys go out on Tuesdays")).to_string();
	assert_eq!(
		line,
		"#12 [decision · workspace] deploys go out on Tuesdays (the user said, 2026-12-04)"
	);
}
