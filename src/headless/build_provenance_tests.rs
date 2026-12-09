#[test]
fn status_is_allowed_for_short_lived_read_only_control() {
	assert!(super::short_lived_action_allowed("status"));
	assert!(!super::short_lived_action_allowed("dispatch"));
	assert!(!super::short_lived_action_allowed("unknown"));
}
