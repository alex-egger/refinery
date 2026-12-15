use super::*;
use crate::run_state::release_task;

/// Keys no other test uses: the pads are one table for the whole process, so the tests that
/// change it keep to their own corners of it.
fn owner(n: usize) -> RunOwner {
	RunOwner::Task(4_000 + n)
}

fn call(
	action: &str,
	text: Option<&str>,
	who: &RunOwner,
) -> Result<String, ToolExecutionError> {
	run(
		&ScratchpadArgs {
			action: action.to_string(),
			text: text.map(str::to_string),
		},
		who,
	)
}

#[test]
fn two_callers_pads_are_isolated() {
	let first = owner(1);
	let second = owner(2);
	call("write", Some("first caller's plan"), &first).unwrap();
	let read = call("read", None, &second).unwrap();
	assert!(read.contains("the pad is empty"), "{read}");
	assert!(!read.contains("first caller"), "{read}");
	let own = call("read", None, &first).unwrap();
	assert!(own.contains("first caller's plan"), "{own}");
}

#[test]
fn a_write_replaces_the_pad_and_an_append_adds_to_it() {
	let who = owner(3);
	call("write", Some("step one"), &who).unwrap();
	let replaced = call("write", Some("step two"), &who).unwrap();
	assert!(replaced.contains("8 of 8000"), "{replaced}");
	let whole = call("read", None, &who).unwrap();
	assert!(
		whole.contains("step two") && !whole.contains("step one"),
		"{whole}"
	);
	let appended = call("append", Some(", then step three"), &who).unwrap();
	assert!(appended.contains("25 of 8000"), "{appended}");
	let whole = call("read", None, &who).unwrap();
	assert!(whole.contains("step two, then step three"), "{whole}");
}

#[test]
fn a_read_of_an_empty_pad_says_so_and_a_clear_empties_it() {
	let who = owner(4);
	let empty = call("read", None, &who).unwrap();
	assert!(empty.contains("0 of 8000"), "{empty}");
	call("write", Some("something to lose"), &who).unwrap();
	let cleared = call("clear", None, &who).unwrap();
	assert!(cleared.contains("0 of 8000"), "{cleared}");
	let after = call("read", None, &who).unwrap();
	assert!(after.contains("the pad is empty"), "{after}");
}

#[test]
fn an_append_past_the_cap_is_refused_with_the_amount_over_and_the_pad_is_unchanged() {
	let who = owner(5);
	let filler = "x".repeat(MAX_PAD_CHARS - 10);
	call("write", Some(&filler), &who).unwrap();
	let refused = call("append", Some("y".repeat(20).as_str()), &who);
	let said = refused.unwrap_err().to_string();
	assert!(said.contains("8010 of 8000"), "{said}");
	assert!(said.contains("10 over the cap"), "{said}");
	let whole = call("read", None, &who).unwrap();
	assert!(!whole.contains('y'), "{whole}");
}

#[test]
fn a_write_past_the_cap_is_refused() {
	let who = owner(6);
	let refused = call("write", Some(&"x".repeat(MAX_PAD_CHARS + 1)), &who);
	let said = refused.unwrap_err().to_string();
	assert!(said.contains("8001"), "{said}");
	assert!(said.contains("1 over the cap"), "{said}");
	let after = call("read", None, &who).unwrap();
	assert!(after.contains("the pad is empty"), "{after}");
}

#[test]
fn a_write_or_an_append_without_text_is_refused() {
	let who = owner(7);
	for action in ["write", "append"] {
		let said = call(action, None, &who).unwrap_err().to_string();
		assert!(said.contains("needs the `text`"), "{said}");
	}
}

#[test]
fn an_unknown_action_is_refused_with_the_four_it_could_have_named() {
	let who = owner(8);
	let said = call("delete", None, &who).unwrap_err().to_string();
	assert!(said.contains("write, append, read, or clear"), "{said}");
}

#[test]
fn the_pad_of_a_finished_task_is_dropped() {
	let who = owner(9);
	call("write", Some("a plan of a task that is over"), &who).unwrap();
	release_task(4_009);
	let after = call("read", None, &who).unwrap();
	assert!(after.contains("the pad is empty"), "{after}");
}
