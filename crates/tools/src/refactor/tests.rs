use super::*;

#[test]
fn replaces_rust_identifiers_without_touching_comments_strings_or_subwords() {
	let src = "\
// old_name in comment
pub fn old_name(old_name_extra: &str) -> &'static str {
	let msg = \"old_name inside string\";
	let _ = old_name_extra;
	\"ok\"
}
fn caller() { old_name(\"x\"); }
";
	let (updated, count) = replace_in_source(src, "old_name", "new_name", true, true);
	assert_eq!(count, 2);
	assert!(updated.contains("// old_name in comment"));
	assert!(updated.contains("\"old_name inside string\""));
	assert!(updated.contains("old_name_extra: &str"));
	assert!(updated.contains("pub fn new_name("));
	assert!(updated.contains("fn caller() { new_name(\"x\"); }"));
}
