use super::*;

#[test]
fn sanitize_id_collapses_separators_and_trims_punctuation() {
	assert_eq!(sanitize_id("  Foo.Bar--BAZ  "), "foo_bar_baz");
	assert_eq!(sanitize_id("a__b___c"), "a_b_c");
	assert_eq!(sanitize_id("!!! leading/trailing ???"), "leading_trailing");
	assert_eq!(sanitize_id("_already_ok_123_"), "already_ok_123");
	assert_eq!(sanitize_id("***"), "");
}
