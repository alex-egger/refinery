//! Workbench actions and palette command catalogue.

use crate::loop_v1::tools::approval::ApprovalDecision;

use super::{CMD_PALETTE, CMD_TAB_NEW, CMD_TAB_NEXT, CMD_TAB_PREV, SessionId};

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

pub fn palette_commands() -> [PaletteCommand; 21] {
	[
		PaletteCommand {
			label: "/help",
			command: "/help",
			hint: "keys & commands",
			action: WorkbenchAction::Command("/help".to_string()),
		},
		PaletteCommand {
			label: "/tab new",
			command: "/tabnew",
			hint: "new session tab",
			action: WorkbenchAction::NewTab(None),
		},
		PaletteCommand {
			label: "/tasks",
			command: "/tasks",
			hint: "task list",
			action: WorkbenchAction::Command("/tasks".to_string()),
		},
		PaletteCommand {
			label: "/convoy list",
			command: "/convoy list",
			hint: "shared convoy DAG",
			action: WorkbenchAction::Command("/convoy list".to_string()),
		},
		PaletteCommand {
			label: "/queue",
			command: "/queue",
			hint: "queued prompts",
			action: WorkbenchAction::Command("/queue".to_string()),
		},
		PaletteCommand {
			label: "/budget",
			command: "/budget",
			hint: "spend & limits",
			action: WorkbenchAction::Command("/budget".to_string()),
		},
		PaletteCommand {
			label: "/verify",
			command: "/verify",
			hint: "verify workspace",
			action: WorkbenchAction::Command("/verify".to_string()),
		},
		PaletteCommand {
			label: "/permissions",
			command: "/permissions",
			hint: "which tools ask",
			action: WorkbenchAction::Command("/permissions".to_string()),
		},
		PaletteCommand {
			label: "/skills",
			command: "/skills",
			hint: "installed skills",
			action: WorkbenchAction::Command("/skills".to_string()),
		},
		PaletteCommand {
			label: "/memory",
			command: "/memory",
			hint: "saved notes",
			action: WorkbenchAction::Command("/memory".to_string()),
		},
		PaletteCommand {
			label: "/sources",
			command: "/sources",
			hint: "fetched sources",
			action: WorkbenchAction::Command("/sources".to_string()),
		},
		PaletteCommand {
			label: "/ach",
			command: "/ach",
			hint: "competing hypotheses",
			action: WorkbenchAction::Command("/ach".to_string()),
		},
		PaletteCommand {
			label: "/watch",
			command: "/watch",
			hint: "watches and a run",
			action: WorkbenchAction::Command("/watch".to_string()),
		},
		PaletteCommand {
			label: "/dossier",
			command: "/dossier",
			hint: "the entities and their links",
			action: WorkbenchAction::Command("/dossier".to_string()),
		},
		PaletteCommand {
			label: "/wargame",
			command: "/wargame",
			hint: "start a game you referee",
			action: WorkbenchAction::Command("/wargame".to_string()),
		},
		PaletteCommand {
			label: "/game",
			command: "/game",
			hint: "auto · end · log · export",
			action: WorkbenchAction::Command("/game".to_string()),
		},
		PaletteCommand {
			label: "/redteam",
			command: "/redteam",
			hint: "four stances, one report",
			action: WorkbenchAction::Command("/redteam".to_string()),
		},
		PaletteCommand {
			label: "/decide",
			command: "/decide",
			hint: "a decision, run in the background",
			action: WorkbenchAction::Command("/decide".to_string()),
		},
		PaletteCommand {
			label: "/audit",
			command: "/audit",
			hint: "the host audit, as a job",
			action: WorkbenchAction::Command("/audit".to_string()),
		},
		PaletteCommand {
			label: "/usage",
			command: "/usage",
			hint: "spend and refusals",
			action: WorkbenchAction::Command("/usage".to_string()),
		},
		PaletteCommand {
			label: "/v",
			command: "/v",
			hint: "cycle verbosity",
			action: WorkbenchAction::Command("/v".to_string()),
		},
	]
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn palette_catalogue_has_all_vertical_slice_commands() {
		let cmds = palette_commands();
		let labels: Vec<_> = cmds.iter().map(|c| c.label).collect();
		for expected in [
			"/help",
			"/tab new",
			"/tasks",
			"/convoy list",
			"/queue",
			"/budget",
			"/verify",
			"/permissions",
			"/skills",
			"/memory",
			"/sources",
			"/ach",
			"/watch",
			"/dossier",
			"/wargame",
			"/game",
			"/redteam",
			"/decide",
			"/audit",
			"/usage",
			"/v",
		] {
			assert!(labels.contains(&expected), "missing {expected}");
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
