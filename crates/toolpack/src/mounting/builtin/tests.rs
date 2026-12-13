use crate::ROOT_NATIVE_TOOL_NAMES;

use super::ABOVE_TOOL_NAMES;

/// The tools mounted from here are the name list without the six the registry adds, in the
/// list's order: nothing below can mount a tool whose type it cannot name, and nothing here
/// mounts one twice.
#[test]
fn the_mounted_tools_are_the_name_list_without_the_registry_six() {
	let below: Vec<&str> = ROOT_NATIVE_TOOL_NAMES
		.iter()
		.copied()
		.filter(|name| !ABOVE_TOOL_NAMES.contains(name))
		.collect();
	assert_eq!(native_tools!(typed_names, _, _), below.as_slice());
	for name in ABOVE_TOOL_NAMES {
		assert!(ROOT_NATIVE_TOOL_NAMES.contains(name), "{name}");
	}
}
