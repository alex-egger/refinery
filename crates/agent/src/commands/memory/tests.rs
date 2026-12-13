use super::*;
use refinery_memory::{Kind, Scope};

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

fn attempt(outcome: &str, fingerprint: &str) -> AttemptRecord {
	AttemptRecord {
		id: 7,
		agent: "root".to_string(),
		kind: "root".to_string(),
		model: "claude-opus-4".to_string(),
		outcome: outcome.to_string(),
		detail: "the model refused the tool call".to_string(),
		source_fingerprint: fingerprint.to_string(),
		started_at: "2026-12-04T18:03:11Z".to_string(),
		ended_at: "2026-12-04T18:04:02Z".to_string(),
	}
}

#[test]
fn an_attempt_reaches_the_first_prompt_with_no_matching_note() {
	let text = preamble_with_attempts(&[], &[attempt("error", "2a94ea8-dirty")]);
	assert!(!text.contains("Notes saved in earlier sessions"));
	assert!(text.contains("What earlier runs attempted"));
	assert!(text.contains("claude-opus-4"));
	assert!(text.contains("2a94ea8-dirty"));
	assert!(text.contains("the model refused the tool call"));
}

#[test]
fn nothing_at_all_leaves_the_first_prompt_alone() {
	assert_eq!(preamble_with_attempts(&[], &[]), String::new());
}

#[test]
fn notes_go_before_the_attempts_when_both_are_there() {
	let text =
		preamble_with_attempts(&[note("deploys go out on Tuesdays")], &[attempt("ok", "")]);
	let notes_at = text.find("Notes saved").expect("the notes are named");
	let attempts_at = text
		.find("What earlier runs attempted")
		.expect("the attempts are named");
	assert!(notes_at < attempts_at);
}

#[test]
fn an_attempt_with_no_source_says_nothing_about_one() {
	let text = attempt_prose(&attempt("ok", ""));
	assert!(!text.contains("source"));
	assert!(text.contains("ok"));
	assert!(text.contains("2026-12-04T18:04:02Z"));
}
