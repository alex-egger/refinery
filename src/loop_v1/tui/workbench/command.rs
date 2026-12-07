//! Workbench actions and the palette, which is the command table.

use crate::loop_v1::{
	command_table::{CommandId, CommandSpec},
	tools::approval::ApprovalDecision,
};

use super::{
	CMD_PALETTE, CMD_TAB_JUMP, CMD_TAB_NEW, CMD_TAB_NEXT, CMD_TAB_PICK, CMD_TAB_PREV,
	SessionId,
};

/// Typed intent from workbench-specific keys / palette entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkbenchAction {
	None,
	OpenPalette,
	ToggleOps,
	NewTab(Option<String>),
	NextTab,
	PrevTab,
	SelectTab(SessionId),
	CloseTab(Option<SessionId>),
	RenameTab(String),
	Tabs,
	/// The live list of tabs, with what each holds and has spent.
	OpenPicker,
	/// Switch to the tab whose call has waited longest.
	JumpToWaiting,
	/// The user's answer to a tool call that was waiting for it.
	Approval {
		session_id: SessionId,
		request_id: u64,
		decision: ApprovalDecision,
	},
	/// Ordinary slash command the host should dispatch.
	Command(String),
}

impl WorkbenchAction {
	/// Wire encoding for hosts that only understand `ComposerAction::Command(String)`.
	pub fn as_command(&self) -> Option<String> {
		match self {
			Self::None => None,
			Self::OpenPalette => Some(CMD_PALETTE.to_string()),
			Self::ToggleOps => Some("/ops".to_string()),
			Self::NewTab(title) => Some(match title {
				Some(title) => format!("{CMD_TAB_NEW} {title}"),
				None => CMD_TAB_NEW.to_string(),
			}),
			Self::NextTab => Some(CMD_TAB_NEXT.to_string()),
			Self::PrevTab => Some(CMD_TAB_PREV.to_string()),
			Self::SelectTab(id) => Some(format!("/tabselect {id}")),
			Self::CloseTab(Some(id)) => Some(format!("/tabclose {id}")),
			Self::CloseTab(None) => Some("/tabclose".to_string()),
			Self::RenameTab(title) => Some(format!("/tabrename {title}")),
			Self::Tabs => Some("/tabs".to_string()),
			Self::OpenPicker => Some(CMD_TAB_PICK.to_string()),
			Self::JumpToWaiting => Some(CMD_TAB_JUMP.to_string()),
			Self::Approval { .. } => None,
			Self::Command(cmd) => Some(cmd.clone()),
		}
	}
}

/// One entry in the command palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteCommand {
	pub label: &'static str,
	pub command: &'static str,
	pub hint: &'static str,
	pub action: WorkbenchAction,
}

/// One palette entry for a table command. The workbench answers its own commands through
/// `handle_command`, so an entry is a command string the host routes back there.
pub fn palette_command(spec: &CommandSpec) -> PaletteCommand {
	PaletteCommand {
		label: spec.name,
		command: spec.name,
		hint: spec.summary,
		action: match spec.id {
			CommandId::Palette => WorkbenchAction::OpenPalette,
			CommandId::Ops => WorkbenchAction::ToggleOps,
			CommandId::TabPick => WorkbenchAction::OpenPicker,
			CommandId::TabJump => WorkbenchAction::JumpToWaiting,
			_ => WorkbenchAction::Command(spec.name.to_string()),
		},
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::command_table::COMMANDS;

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
}
