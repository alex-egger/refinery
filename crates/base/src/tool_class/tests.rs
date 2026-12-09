use super::*;

#[test]
fn every_class_has_a_group_name() {
	for class in CLASSES {
		assert_eq!(
			PermissionClass::group(class.label()),
			Some(Group::Class(class))
		);
		assert_eq!(
			PermissionClass::group(&format!(" {} ", class.label().to_uppercase())),
			Some(Group::Class(class))
		);
	}
	assert_eq!(PermissionClass::group("all"), Some(Group::All));
	assert_eq!(PermissionClass::group("nonsense"), None);
}

#[test]
fn the_prompt_describes_a_tool_by_its_own_words_or_its_class() {
	assert_eq!(verb("delete_file", PermissionClass::Write), "delete");
	assert_eq!(
		verb("some_mcp_tool", PermissionClass::Write),
		"change something"
	);
	assert_eq!(verb("some_mcp_tool", PermissionClass::Read), "read");
}
