use super::*;
use crate::command_table::COMMANDS;

#[test]
fn the_palette_is_the_whole_command_table() {
	let cmds: Vec<PaletteCommand> = COMMANDS.iter().map(palette_command).collect();
	assert_eq!(cmds.len(), COMMANDS.len());
	for (cmd, spec) in cmds.iter().zip(COMMANDS) {
		assert_eq!(cmd.label, spec.name);
		assert_eq!(cmd.hint, spec.summary);
		assert!(
			cmd.action.as_command().is_some(),
			"{} has no wire form the host can route",
			spec.name
		);
	}
}

#[test]
fn action_wire_encoding_round_trips_through_command_protocol() {
	assert_eq!(
		WorkbenchAction::OpenPalette.as_command().as_deref(),
		Some("/palette")
	);
	assert_eq!(
		WorkbenchAction::NewTab(Some("alpha".into()))
			.as_command()
			.as_deref(),
		Some("/tabnew alpha")
	);
	assert_eq!(
		WorkbenchAction::Command("/help".into())
			.as_command()
			.as_deref(),
		Some("/help")
	);
}
