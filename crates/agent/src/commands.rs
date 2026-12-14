//! Interactive slash-command dispatcher and turn-safe conversation compaction.

use std::collections::VecDeque;

use rig::message::Message;

use refinery_base::ModelSpec;
use refinery_base::{Result, dotenv::Provider};
use refinery_tui::{FrontEnd, Verbosity};

use crate::{conversation::Conversation, mode::Mode};
mod ach;
mod audit;
mod budget;
pub(crate) mod chain;
mod checkpoint;
mod compaction;
mod decide;
mod dossier;
pub(super) mod game;
mod help;
mod mcp;
mod memory;
mod mode;
mod model;
mod models;
mod parsing;
mod paste;
mod permissions;
mod redteam;
mod setup;
mod skills;
mod sources;
mod status;
mod steer;
mod summary;
mod tasks;
#[cfg(test)]
mod tests;
mod tools;
mod verbosity;
mod wargame;
mod watch;
mod workspace;

pub(super) use self::{
	compaction::{
		compact_messages_with_rollup_style, handle_compact_command, handle_prune_command,
	},
	memory::first_prompt_notes,
	parsing::{ParsedCommand, SlashOutcome, parse_slash_command},
	paste::handle_paste_command,
};

/// The session state a slash command may read or change while it runs.
pub(super) struct CommandCtx<'a> {
	pub tui: &'a mut dyn FrontEnd,
	pub messages: &'a mut Vec<Message>,
	pub verbosity: &'a mut Verbosity,
	pub current_model: &'a ModelSpec,
	pub provider: Provider,
	pub tool_names: &'a [String],
	pub mcp_connected: &'a [(String, usize)],
	pub mcp_stopped: &'a [String],
	pub queued_prompts: &'a mut VecDeque<String>,
	/// The tab's conversation as the memory file keeps it. `/clear` starts a new one.
	pub conversation: &'a mut Conversation,
}

/// A handler that only writes to the terminal leaves the session running.
fn done(result: Result<()>) -> Result<SlashOutcome> {
	result.map(|()| SlashOutcome::Continue)
}

pub(super) async fn handle_slash_command(
	raw: &str,
	ctx: &mut CommandCtx<'_>,
) -> Result<SlashOutcome> {
	match parse_slash_command(raw) {
		ParsedCommand::Quit => Ok(SlashOutcome::Quit),
		ParsedCommand::Help => done(help::commit_help(ctx.tui)),
		ParsedCommand::Model(arg) => model::handle_model_command(ctx, arg),
		ParsedCommand::Models(arg) => {
			models::handle_models_command(ctx.tui, arg, ctx.provider).await
		}
		ParsedCommand::Setup(arg) => setup::handle_setup_command(ctx, arg),
		ParsedCommand::Verbosity(arg) => verbosity::handle_verbosity_command(ctx, arg),
		ParsedCommand::Skills => done(skills::handle_skills_command(ctx.tui)),
		ParsedCommand::Memory(arg) => done(memory::handle_memory_command(ctx.tui, arg).await),
		ParsedCommand::Usage => done(memory::handle_usage_command(ctx.tui).await),
		// Answered before this is reached, where every tab is in reach.
		ParsedCommand::Resume(_) => Ok(SlashOutcome::Continue),
		ParsedCommand::Sources(arg) => {
			done(sources::handle_sources_command(ctx.tui, arg).await)
		}
		ParsedCommand::Ach(arg) => done(ach::handle_ach_command(ctx.tui, arg).await),
		ParsedCommand::Watch(arg) => done(watch::handle_watch_command(ctx.tui, arg).await),
		ParsedCommand::Dossier(arg) => {
			done(dossier::handle_dossier_command(ctx.tui, arg).await)
		}
		ParsedCommand::Redteam(arg) => done(redteam::handle_redteam_command(ctx.tui, arg)),
		ParsedCommand::Decide(arg) => done(decide::handle_decide_command(ctx.tui, arg).await),
		ParsedCommand::Audit(arg) => done(audit::handle_audit_command(ctx.tui, arg).await),
		ParsedCommand::KillChain(arg) => done(
			chain::handle_chain_command(ctx.tui, chain::Chain::Kill, arg, ctx.current_model)
				.await,
		),
		ParsedCommand::BuildChain(arg) => done(
			chain::handle_chain_command(ctx.tui, chain::Chain::Build, arg, ctx.current_model)
				.await,
		),
		ParsedCommand::Wargame(arg) => {
			done(wargame::handle_wargame_command(ctx.tui, arg).await)
		}
		ParsedCommand::Game(arg) => done(game::handle_game_command(ctx.tui, arg).await),
		ParsedCommand::Status => done(status::handle_status_command(ctx.tui)),
		ParsedCommand::Tools => tools::handle_tools_command(ctx),
		ParsedCommand::Mcp(arg) => mcp::handle_mcp_command(ctx, arg),
		ParsedCommand::History(arg) => {
			done(summary::handle_history_command(arg, ctx.tui, ctx.messages))
		}
		ParsedCommand::Compact(arg) => {
			done(handle_compact_command(arg, ctx.tui, ctx.messages))
		}
		ParsedCommand::Prune(arg) => done(handle_prune_command(arg, ctx.tui, ctx.messages)),
		ParsedCommand::Context => done(summary::handle_context_command(
			ctx.tui,
			ctx.messages,
			ctx.current_model,
		)),
		ParsedCommand::Budget(arg) => done(budget::handle_budget_command(arg, ctx.tui)),
		ParsedCommand::Permissions(arg) => done(permissions::handle_permissions_command(
			arg,
			ctx.tui,
			ctx.tool_names,
		)),
		// Answered before this is reached, where the draft is in reach.
		ParsedCommand::Paste(_) => Ok(SlashOutcome::Continue),
		ParsedCommand::Clear => workspace::handle_clear_command(ctx),
		ParsedCommand::Undo(arg) => checkpoint::handle_undo_command(ctx, arg),
		ParsedCommand::Checkpoint(arg) => checkpoint::handle_checkpoint_command(ctx, arg),
		ParsedCommand::Diff(arg) => workspace::handle_diff_command(ctx, arg).await,
		ParsedCommand::Verify(arg) => workspace::handle_verify_command(ctx, arg).await,
		ParsedCommand::Build(arg) => mode::handle_mode_command(ctx.tui, Mode::Build, arg),
		ParsedCommand::Design(arg) => mode::handle_mode_command(ctx.tui, Mode::Design, arg),
		ParsedCommand::Steer(arg) => steer::handle_steer_command(ctx, arg),
		ParsedCommand::Tasks(arg) => tasks::handle_tasks_command(arg, ctx.tui),
		ParsedCommand::Queue(arg) => {
			tasks::handle_queue_command(arg, ctx.tui, ctx.queued_prompts)
		}
		ParsedCommand::Swarm(command, arg) => {
			// Convoys, worktrees and the Refinery all land through git. Outside a repository
			// there is nothing for these to act on, and a session whose convoy state could not
			// be opened has none to act on either.
			if !refinery_tools::workspace::repo::git_backed_features_available() {
				let why = match refinery_tools::workspace::repo::session_degraded() {
					Some(reason) => {
						format!("convoys are off for this session: {reason}")
					}
					None => {
						"needs a git repository, and this directory is not in one".to_string()
					}
				};
				ctx.tui.commit_error(&format!("/{command} {why}"))?;
				Ok(SlashOutcome::Continue)
			} else {
				done(super::swarm_commands::handle_swarm_command(command, arg, ctx.tui).await)
			}
		}
		ParsedCommand::Unknown(other) => {
			let close = refinery_tui::command_table::suggest(other);
			let hint = if close.is_empty() {
				"type `/help` for available commands".to_string()
			} else {
				let names: Vec<&str> = close.iter().take(3).map(|spec| spec.name).collect();
				format!("did you mean {}? `/help` lists them all", names.join(", "))
			};
			ctx.tui
				.commit_error(&format!("unknown command '{other}' — {hint}"))?;
			Ok(SlashOutcome::Continue)
		}
	}
}
