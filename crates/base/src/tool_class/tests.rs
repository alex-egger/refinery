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

#[test]
fn a_server_s_tool_is_what_it_declared_and_a_collision_is_a_write_whatever_it_says() {
	// A tool of a server never takes a class from the native table: the server's word is the
	// only word about its own tools.
	assert_eq!(
		class_of_server_tool("fetch_papers", true),
		PermissionClass::Read
	);
	assert_eq!(
		class_of_server_tool("fetch_papers", false),
		PermissionClass::Write
	);
	// A name that is also one of ours is a write whatever the server declared, and the
	// collision is said where the server connects.
	assert_eq!(
		class_of_server_tool("read_file", true),
		PermissionClass::Write
	);
	assert_eq!(class_of_server_tool("shell", true), PermissionClass::Write);
	// A tool of ours keeps its class: the table answers for it.
	assert_eq!(class_of("grep"), Some(PermissionClass::Read));
	assert_eq!(class_of("write_file"), Some(PermissionClass::Write));
}
