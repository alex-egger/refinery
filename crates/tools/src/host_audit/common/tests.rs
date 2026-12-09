use super::*;

#[test]
fn output_is_cut_on_a_characters_edge() {
	let mut text = "€".repeat(133_334);
	text.push_str(" and more after the cap");
	cap(&mut text);
	assert_eq!(text.len(), OUTPUT_CAP - 1);
	assert!(text.ends_with('€'));
	let mut short = "short".to_string();
	cap(&mut short);
	assert_eq!(short, "short");
}

#[test]
fn a_command_inherits_nothing_unless_it_names_what_it_does() {
	let plain = Cmd::new("a listing", "/usr/bin/true", &[], 5);
	assert!(plain.inherit.is_empty());
	let session = plain
		.inheriting(&["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"])
		.inherit;
	assert_eq!(session, ["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"]);
}
