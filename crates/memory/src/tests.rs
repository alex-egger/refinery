use super::*;

#[test]
fn a_preamble_puts_the_stale_warning_in_front_of_the_notes() {
	let note = |id: i64, text: &str, updated_at: &str| Note {
		id,
		scope: Scope::Global,
		kind: Kind::HowTo,
		text: text.to_string(),
		origin: "the user".to_string(),
		updated_at: updated_at.to_string(),
		recalled: 0,
	};
	assert_eq!(
		preamble(&[]),
		"Notes saved in earlier sessions that match this request. They may be stale: check them against what you see before relying on them.\n\n\n"
	);
	let text = preamble(&[
		note(3, "run `cargo fmt` first", "2026-12-01T10:00:00Z"),
		note(4, "answers end with a summary", "2026-12-02T10:00:00Z"),
	]);
	assert_eq!(
		text,
		"Notes saved in earlier sessions that match this request. They may be stale: check them against what you see before relying on them.\n\n\
			 #3 [how_to · global] run `cargo fmt` first (the user, 2026-12-01)\n\
			 #4 [how_to · global] answers end with a summary (the user, 2026-12-02)\n\n"
	);
}

#[test]
fn a_timestamp_is_its_date_and_the_clock() {
	let stamp = now();
	assert_eq!(stamp.len(), 20, "{stamp}");
	assert!(stamp.ends_with('Z'), "{stamp}");
	assert_eq!(&stamp[4..5], "-");
	assert_eq!(&stamp[10..11], "T");
	assert_eq!(date_of(&stamp), Some(&stamp[..10]));
	assert_eq!(date_of("not a date"), None);
}

#[test]
fn one_is_singular_and_two_is_not() {
	assert_eq!(counted(1, "note"), "1 note");
	assert_eq!(counted(0, "note"), "0 notes");
	assert_eq!(counted(2, "note"), "2 notes");
	assert_eq!(counted(46, "tool call"), "46 tool calls");
	assert_eq!(counted(1_234, "call"), "1,234 calls");
	assert_eq!(times(0), "0 times");
	assert_eq!(times(1), "once");
	assert_eq!(times(2), "twice");
	assert_eq!(times(7), "7 times");
}

#[test]
fn the_words_a_call_takes_for_scope_and_kind() {
	assert_eq!(Scope::parse(" Project "), Some(Scope::Workspace));
	assert_eq!(Scope::parse("GLOBAL"), Some(Scope::Global));
	assert_eq!(Scope::parse("everywhere"), None);
	assert_eq!(Kind::parse("how-to"), Some(Kind::HowTo));
	assert_eq!(Kind::parse("Decision"), Some(Kind::Decision));
	assert_eq!(Kind::parse("thought"), None);
	assert_eq!(Kind::HowTo.name(), "how_to");
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to the one installed file"
)]
async fn without_an_installed_file_a_test_is_told_so_and_nothing_is_opened() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();
	assert!(open_store().is_none());
	let Opened::Off(reason) = open().await else {
		panic!("a test must not open the user's memory file");
	};
	assert!(reason.contains("not opened by a test"), "{reason}");
	reset_for_tests();
}
