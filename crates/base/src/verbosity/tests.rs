use super::*;

#[test]
fn verbosity_cycles_and_parses_serde_aliases() {
	assert_eq!(Verbosity::Verbose.cycle(), Verbosity::Full);
	assert_eq!(Verbosity::Full.cycle(), Verbosity::Compact);
	assert_eq!(Verbosity::Compact.cycle(), Verbosity::Verbose);

	assert_eq!(Verbosity::from_arg("Full"), Some(Verbosity::Full));
	assert_eq!(Verbosity::from_arg("quiet"), Some(Verbosity::Compact));
	assert_eq!(Verbosity::from_arg("v"), Some(Verbosity::Verbose));
	assert_eq!(Verbosity::from_arg("invalid"), None);
	assert_eq!(
		serde_json::to_string(&Verbosity::Compact).unwrap(),
		"\"compact\""
	);
}
