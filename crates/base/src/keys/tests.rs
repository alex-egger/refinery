use super::*;

#[test]
fn a_key_that_came_back_in_an_answer_is_taken_out() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();
	assert_eq!(
		redacted("key sk-abcdef0123456789 here"),
		"key sk-abcdef0123456789 here"
	);
	set_for_tests(serde_json::from_str(r#"{"brave":"BSAabcdef0123456789"}"#).unwrap());
	assert_eq!(
		redacted("Invalid key BSAabcdef0123456789 for this plan"),
		"Invalid key [key] for this plan"
	);
	assert_eq!(
		format!("{:?}", keys()),
		"Keys { set: [\"brave\"] }",
		"a key is named and never printed"
	);
	reset_for_tests();
	assert!(keys().named().is_empty());
}
