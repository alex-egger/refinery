//! Terminal events: a resize, a paste, and the keys the workbench and the composer take.

use crossterm::event::{Event, KeyEvent, KeyEventKind};
use ratatui::text::Line;

use super::{super::AgentLoop, state::LoopState};
use crate::{
	dispatch::{CommandDispatch, dispatch_command},
	session,
	submit::{cancel_active_turn, recall_for_first_prompt, retry_active_turn, submit_prompt},
	turns::{SessionTurn, active_session_index},
};
use refinery_base::Result;
use refinery_tools::approval::resolve_approval;
use refinery_tui::{
	ComposerAction, FrontEnd, KeyRoute, SecretAnswer,
	cards::{body, dim},
};

/// Act on one terminal event. `true` means the session ends.
pub(super) async fn handle_term_event<'a>(
	agent: &'a AgentLoop,
	ev: Event,
	tui: &mut dyn FrontEnd,
	sessions: &mut Vec<session::SessionState>,
	active_turns: &mut Vec<SessionTurn<'a>>,
	state: &mut LoopState,
) -> Result<bool> {
	match ev {
		Event::Resize(_, _) => {
			tui.handle_resize();
			state.dirty = true;
		}
		Event::Paste(pasted) => {
			if let Some(prompt) = state.pending_secret.as_mut() {
				// A key being typed takes the paste, and nothing else does.
				prompt.paste(&pasted);
			} else if tui.workbench().picker().open {
				// The picker takes no text: a paste lands nowhere rather than in the
				// composer behind it.
			} else if tui.workbench().palette().open {
				let palette = tui.workbench_mut().palette_mut();
				palette.query.insert_str(palette.query_cursor, &pasted);
				palette.query_cursor += pasted.len();
				palette.selection = 0;
			} else if let Some(index) = active_session_index(tui, sessions) {
				sessions[index].composer.insert_paste(&pasted);
			}
			state.dirty = true;
		}
		Event::Key(key) if key.kind != KeyEventKind::Release => {
			state.dirty = true;
			if state.pending_secret.is_some() {
				return answer_secret(key, tui, state);
			}
			return handle_key(agent, key, tui, sessions, active_turns, state).await;
		}
		_ => {}
	}
	Ok(false)
}

/// Route one key: the workbench takes it, it names an action, or the composer sees it.
async fn handle_key<'a>(
	agent: &'a AgentLoop,
	key: KeyEvent,
	tui: &mut dyn FrontEnd,
	sessions: &mut Vec<session::SessionState>,
	active_turns: &mut Vec<SessionTurn<'a>>,
	state: &mut LoopState,
) -> Result<bool> {
	match tui.workbench_mut().route_key(key) {
		KeyRoute::Consumed => Ok(false),
		KeyRoute::Action(action) => {
			// Encode once, then let Workbench::handle_command apply the action
			// once through the same guarded path as typed slash commands.
			if let refinery_tui::WorkbenchAction::Approval {
				session_id,
				request_id,
				decision,
			} = &action
				// The call is waiting on this and runs or refuses from here.
				&& let Err(error) = resolve_approval(*session_id, *request_id, *decision)
			{
				tui.commit_error(&format!("approval: {error}"))?;
			}
			match action.as_command() {
				Some(command) => {
					dispatch(agent, &command, tui, sessions, active_turns, state).await
				}
				None => Ok(false),
			}
		}
		KeyRoute::Ignored => {
			let Some(index) = active_session_index(tui, sessions) else {
				return Ok(false);
			};
			let composer_key = ComposerKey {
				index,
				was_empty: sessions[index].composer.is_empty(),
			};
			let action = sessions[index].composer.handle_key(key);
			handle_composer_action(
				agent,
				action,
				composer_key,
				tui,
				sessions,
				active_turns,
				state,
			)
			.await
		}
	}
}

/// Which tab's composer made the action, and whether it was empty before the key.
struct ComposerKey {
	index: usize,
	was_empty: bool,
}

/// What the composer made of the key, and what that asks of the session.
async fn handle_composer_action<'a>(
	agent: &'a AgentLoop,
	action: ComposerAction,
	composer_key: ComposerKey,
	tui: &mut dyn FrontEnd,
	sessions: &mut Vec<session::SessionState>,
	active_turns: &mut Vec<SessionTurn<'a>>,
	state: &mut LoopState,
) -> Result<bool> {
	let active_id = sessions[composer_key.index].id;
	match action {
		ComposerAction::None => {}
		ComposerAction::Command(cmd) => {
			return dispatch(agent, &cmd, tui, sessions, active_turns, state).await;
		}
		ComposerAction::Submit(input) => {
			return submit_input(
				agent,
				input,
				composer_key.index,
				tui,
				sessions,
				active_turns,
				state,
			)
			.await;
		}
		ComposerAction::RetryNow => {
			retry_active_turn(tui, active_turns, active_id);
		}
		ComposerAction::CancelStream => {
			cancel_active_turn(tui, sessions, active_turns, active_id)?;
		}
		ComposerAction::Interrupt => {
			if !cancel_active_turn(tui, sessions, active_turns, active_id)? {
				if !composer_key.was_empty {
					if let Some(index) = active_session_index(tui, sessions) {
						sessions[index].composer.clear();
					}
				} else {
					return Ok(true);
				}
			}
		}
		ComposerAction::Exit => return Ok(true),
	}
	Ok(false)
}

/// A submitted line: a slash command, a ruling for the tab's game, or a prompt for the model.
async fn submit_input<'a>(
	agent: &'a AgentLoop,
	input: String,
	session_index: usize,
	tui: &mut dyn FrontEnd,
	sessions: &mut Vec<session::SessionState>,
	active_turns: &mut Vec<SessionTurn<'a>>,
	state: &mut LoopState,
) -> Result<bool> {
	if input.starts_with('/') {
		return dispatch(agent, &input, tui, sessions, active_turns, state).await;
	}
	let active_id = sessions[session_index].id;
	if refinery_legacy_matrix_wargame::tabs::hint_for(active_id).is_some() {
		// The tab's game waits on its table, so the line is a ruling and not a prompt: it goes
		// to the game, and nothing reaches the model.
		let handed = refinery_legacy_matrix_wargame::tabs::with_game(active_id, |game| {
			game.handle.clone()
		});
		match handed.map(|handle| handle.submit_rulings(&input)) {
			Some(Ok(_)) => {}
			Some(Err(sentence)) => {
				// The parser's own sentence: the game keeps waiting, and says so on its hint.
				tui.commit_error(&sentence.to_string())?;
			}
			None => {
				tui.commit_error("no game waits in this tab: send the prompt again")?;
			}
		}
		return Ok(false);
	}
	if let Some(analyst) = crate::commands::chain::session_chain(active_id) {
		// This tab is in an analyst's session: the line is its next question, and the answer
		// lands here. The tab's own model is not asked.
		let Some(index) = active_session_index(tui, sessions) else {
			return Ok(false);
		};
		let scope = sessions[index].scope.clone();
		tui.set_output_session(active_id);
		refinery_tools::session::with_session_scope(
			scope,
			crate::commands::chain::ask(tui, analyst, active_id, &input, &agent.active_model),
		)
		.await?;
		return Ok(false);
	}
	recall_for_first_prompt(&input, tui, sessions).await?;
	submit_prompt(
		input,
		&agent.agent,
		tui,
		sessions,
		active_turns,
		state.pending_model_switch.is_some() || state.pending_mcp.is_some(),
	)?;
	Ok(false)
}

/// While a key is being typed, every key is the prompt's: none of them reach the composer or
/// the workbench. The answer is saved here, and the session goes back to what it was.
fn answer_secret(
	key: KeyEvent,
	tui: &mut dyn FrontEnd,
	state: &mut LoopState,
) -> Result<bool> {
	let Some(prompt) = state.pending_secret.as_mut() else {
		return Ok(false);
	};
	let Some(answer) = prompt.key(key) else {
		return Ok(false);
	};
	state.pending_secret = None;
	match answer {
		SecretAnswer::Cancelled => {
			tui.commit_system_note("setup", vec![Line::from(dim("no key was saved"))])?;
		}
		SecretAnswer::Typed(typed) => {
			match refinery_base::dotenv::save_api_key(&typed, None, None) {
				Ok(saved) => {
					let mut lines = vec![Line::from(body(format!(
						"the key is saved in {}",
						saved.path.display()
					)))];
					if saved.dropped_local {
						lines.push(Line::from(dim(
							"`provider = \"local\"` was taken out of that file, so the key is used",
						)));
					}
					lines.push(Line::from(dim(
						"this session keeps the key it started with: restart refinery to answer through \
					 this one",
					)));
					tui.commit_system_note("setup", lines)?;
				}
				Err(error) => tui.commit_error(&error.to_string())?,
			}
		}
	}
	Ok(false)
}

/// Run a slash command through the one guarded path, and say whether it asked to quit.
async fn dispatch<'a>(
	agent: &'a AgentLoop,
	raw: &str,
	tui: &mut dyn FrontEnd,
	sessions: &mut Vec<session::SessionState>,
	active_turns: &mut Vec<SessionTurn<'a>>,
	state: &mut LoopState,
) -> Result<bool> {
	let action = dispatch_command(CommandDispatch {
		raw,
		agent: &agent.agent,
		tui: &mut *tui,
		sessions: &mut *sessions,
		turns: &mut *active_turns,
		current_model: &agent.active_model,
		provider: agent.env.provider,
		tool_names: &state.tool_names,
		mcp_connected: &agent.registry.mcp_connected,
		mcp_stopped: &agent.registry.mcp_stopped(),
		pending_model_switch: &mut state.pending_model_switch,
		pending_mcp: &mut state.pending_mcp,
		pending_secret: &mut state.pending_secret,
	})
	.await?;
	Ok(action == session::SessionAction::Quit)
}
