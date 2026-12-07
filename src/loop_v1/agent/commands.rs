//! Interactive slash-command dispatcher and turn-safe conversation compaction.

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};
use rig::message::Message;

use crate::{
	Result,
	loop_v1::{
		dotenv::Provider,
		model::{
			ANTHROPIC_MODELS, CHEAP_MODEL, DEFAULT_MODEL, GLM_5_3, LOCAL_MODEL, ModelSpec,
			OPENAI_MODELS,
		},
		tui::{
			InlineTui, Verbosity,
			theme::{
				ACCENT_OK, ACCENT_WARN, BRAND_CYAN, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM,
				TEXT_MUTED,
			},
		},
	},
};

/// The models `/model` suggests on a provider: the presets on a compatible endpoint, and the
/// provider's own otherwise.
fn switchable(provider: Provider) -> String {
	match provider {
		Provider::Compatible => {
			format!("kimi ({DEFAULT_MODEL}) · glm ({GLM_5_3}) · cheap ({CHEAP_MODEL})")
		}
		Provider::OpenAi => OPENAI_MODELS.join(" · "),
		Provider::Anthropic => ANTHROPIC_MODELS.join(" · "),
		Provider::Local => format!("local ({LOCAL_MODEL}), the one model this machine serves"),
	}
}

mod ach;
mod audit;
mod budget;
mod compaction;
mod decide;
mod dossier;
pub(super) mod game;
mod help;
mod memory;
mod models;
mod parsing;
mod paste;
mod permissions;
mod redteam;
mod skills;
mod sources;
mod status;
mod summary;
mod tasks;
#[cfg(test)]
mod tests;
mod wargame;
mod watch;

pub(super) use self::{
	compaction::{
		compact_messages_with_rollup_style, handle_compact_command, handle_prune_command,
	},
	memory::first_prompt_notes,
	parsing::{ParsedCommand, SlashOutcome, parse_slash_command},
	paste::handle_paste_command,
};

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_slash_command(
	raw: &str,
	tui: &mut InlineTui,
	messages: &mut Vec<Message>,
	verbosity: &mut Verbosity,
	current_model: &ModelSpec,
	provider: Provider,
	tool_names: &[String],
	mcp_connected: &[(String, usize)],
	mcp_stopped: &[String],
	queued_prompts: &mut std::collections::VecDeque<String>,
) -> Result<SlashOutcome> {
	match parse_slash_command(raw) {
		ParsedCommand::Quit => return Ok(SlashOutcome::Quit),
		ParsedCommand::Help => help::commit_help(tui)?,
		ParsedCommand::Model(arg) => {
			if arg.is_empty() {
				let mut lines = vec![
					Line::from(vec![
						Span::styled("active:  ", Style::default().fg(TEXT_DIM)),
						Span::styled(
							current_model.to_string(),
							Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
						),
					]),
					Line::from(vec![
						Span::styled("models:  ", Style::default().fg(TEXT_DIM)),
						Span::styled(switchable(provider), Style::default().fg(TEXT_MUTED)),
					]),
					Line::from(Span::styled(
						"/model <id> takes any model ID the provider serves",
						Style::default().fg(TEXT_DIM),
					)),
				];
				// With no key, the models that answer are the ones on this machine.
				if provider == Provider::Local {
					lines.push(Line::from(Span::styled(
						"/models lists the models on this machine and puts one on or takes one off",
						Style::default().fg(TEXT_DIM),
					)));
				}
				tui.commit_system_note("model configuration", lines)?;
			} else {
				// An identifier the run cannot take is a card, not a crash: an `Err` out of a
				// slash command is fatal to the terminal.
				let spec: ModelSpec = match arg.parse() {
					Ok(spec) => spec,
					Err(error) => {
						tui.commit_error(&format!("'{arg}' is not a model: {error}"))?;
						return Ok(SlashOutcome::Continue);
					}
				};
				// The server on this machine serves one model. Anywhere else it is a fresh
				// start away, with no key to remove.
				if provider == Provider::Local && spec != ModelSpec::Local {
					tui.commit_error(&format!(
						"'{arg}' is not served here: the server on this machine has one model, {LOCAL_MODEL}. Add an API key to use another."
					))?;
					return Ok(SlashOutcome::Continue);
				}
				if provider != Provider::Local && spec == ModelSpec::Local {
					tui.commit_error(&format!(
						"'{arg}' is the model on this machine, used when no API key is found. Start refinery with REFINERY_PROVIDER=local to try it."
					))?;
					return Ok(SlashOutcome::Continue);
				}
				// The presets are OpenRouter IDs, which only a compatible endpoint serves.
				if provider != Provider::Compatible && !matches!(spec, ModelSpec::Custom(_)) {
					tui.commit_error(&format!(
						"'{arg}' is an OpenRouter preset, and this key is on {provider}. `/model` lists the ones to use."
					))?;
					return Ok(SlashOutcome::Continue);
				}
				return Ok(SlashOutcome::SwitchModel(spec));
			}
		}
		ParsedCommand::Models(arg) => {
			return models::handle_models_command(tui, arg, provider).await;
		}
		ParsedCommand::Verbosity(arg) => {
			*verbosity = if arg.is_empty() {
				verbosity.cycle()
			} else if let Some(v) = Verbosity::from_arg(arg) {
				v
			} else {
				tui.commit_error(&format!(
					"unknown verbosity '{arg}' (expected: verbose, full, or compact)"
				))?;
				return Ok(SlashOutcome::Continue);
			};
			tui.commit_system_note(
				"verbosity updated",
				vec![Line::from(vec![
					Span::styled("mode set to ", Style::default().fg(TEXT_BODY)),
					Span::styled(
						verbosity.label(),
						Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
					),
				])],
			)?;
		}
		ParsedCommand::Skills => skills::handle_skills_command(tui)?,
		ParsedCommand::Memory(arg) => memory::handle_memory_command(tui, arg).await?,
		ParsedCommand::Usage => memory::handle_usage_command(tui).await?,
		ParsedCommand::Sources(arg) => sources::handle_sources_command(tui, arg).await?,
		ParsedCommand::Ach(arg) => ach::handle_ach_command(tui, arg).await?,
		ParsedCommand::Watch(arg) => watch::handle_watch_command(tui, arg).await?,
		ParsedCommand::Dossier(arg) => dossier::handle_dossier_command(tui, arg).await?,
		ParsedCommand::Redteam(arg) => redteam::handle_redteam_command(tui, arg)?,
		ParsedCommand::Decide(arg) => decide::handle_decide_command(tui, arg).await?,
		ParsedCommand::Audit(arg) => audit::handle_audit_command(tui, arg).await?,
		ParsedCommand::Wargame(arg) => wargame::handle_wargame_command(tui, arg).await?,
		ParsedCommand::Game(arg) => game::handle_game_command(tui, arg).await?,
		ParsedCommand::Status => status::handle_status_command(tui)?,
		ParsedCommand::Tools => {
			let mcp_label = if mcp_connected.is_empty() {
				"none".to_string()
			} else {
				mcp_connected
					.iter()
					.map(|(n, count)| format!("{n} ({count})"))
					.collect::<Vec<_>>()
					.join(" · ")
			};
			let mut lines = vec![Line::from(vec![
				Span::styled("mcp servers: ", Style::default().fg(TEXT_DIM)),
				Span::styled(mcp_label, Style::default().fg(ACCENT_OK)),
			])];
			for name in tool_names {
				lines.push(Line::from(vec![
					Span::styled("• ", Style::default().fg(BRAND_CYAN)),
					Span::styled(name.clone(), Style::default().fg(TEXT_BODY)),
				]));
			}
			tui.commit_system_note(
				&format!("registered tools ({})", tool_names.len()),
				lines,
			)?;
		}
		ParsedCommand::Mcp(arg) => {
			let mut parts = arg.splitn(2, char::is_whitespace);
			let action = parts.next().unwrap_or("");
			let target = parts.next().map(str::trim).filter(|s| !s.is_empty());
			match action {
				"" | "status" => {
					let connected = if mcp_connected.is_empty() {
						"none".to_string()
					} else {
						mcp_connected
							.iter()
							.map(|(name, count)| format!("{name} ({count} tools)"))
							.collect::<Vec<_>>()
							.join(" · ")
					};
					let mut lines = vec![Line::from(format!("on: {connected}"))];
					if !mcp_stopped.is_empty() {
						lines.push(Line::from(format!("off: {}", mcp_stopped.join(", "))));
					}
					lines.push(Line::from(
						"turn on: /mcp on [server|*] · turn off: /mcp off [server|*]",
					));
					tui.commit_system_note("mcp status", lines)?;
				}
				"on" | "discover" => {
					return Ok(SlashOutcome::DiscoverMcp(target.unwrap_or("*").to_string()));
				}
				"off" | "stop" => {
					return Ok(SlashOutcome::OffMcp(target.unwrap_or("*").to_string()));
				}
				_ => {
					tui.commit_error(
						"usage: /mcp [status] | /mcp on [server|*] | /mcp off [server|*]",
					)?;
				}
			}
		}

		ParsedCommand::History(arg) => summary::handle_history_command(arg, tui, messages)?,
		ParsedCommand::Compact(arg) => handle_compact_command(arg, tui, messages)?,
		ParsedCommand::Prune(arg) => handle_prune_command(arg, tui, messages)?,
		ParsedCommand::Context => {
			summary::handle_context_command(tui, messages, current_model)?
		}
		ParsedCommand::Budget(arg) => budget::handle_budget_command(arg, tui)?,
		ParsedCommand::Permissions(arg) => {
			permissions::handle_permissions_command(arg, tui, tool_names)?
		}
		// Answered before this is reached, where the draft is in reach.
		ParsedCommand::Paste(_) => {}
		ParsedCommand::Clear => {
			let count = messages.len();
			messages.clear();
			tui.commit_system_note(
				"history cleared",
				vec![Line::from(Span::styled(
					format!("cleared {count} messages"),
					Style::default().fg(TEXT_BODY),
				))],
			)?;
		}
		ParsedCommand::Undo(arg) => {
			let target = if arg.trim().is_empty() {
				None
			} else {
				Some(arg.trim())
			};
			match crate::loop_v1::tools::checkpoint::CHECKPOINT_MGR.restore(target) {
				Ok((name, reverted)) => {
					let summary = if reverted.is_empty() {
						format!("restored '{name}' (workspace files were already identical)")
					} else {
						format!(
							"restored '{name}' — reverted {} file(s):\n{}",
							reverted.len(),
							reverted.join("\n")
						)
					};
					tui.commit_system_note(
						"workspace undo ✓",
						vec![Line::from(Span::styled(
							summary,
							Style::default().fg(TEXT_BODY),
						))],
					)?;
				}
				Err(e) => {
					tui.commit_error(&format!("undo failed: {e}"))?;
				}
			}
		}
		ParsedCommand::Checkpoint(arg) => {
			let sub = if arg.trim().is_empty() {
				"list"
			} else {
				arg.trim()
			};
			let (sub_cmd, sub_arg) = sub
				.split_once(' ')
				.map(|(a, b)| (a.trim(), Some(b.trim())))
				.unwrap_or((sub, None));
			match sub_cmd {
				"save" => {
					match crate::loop_v1::tools::checkpoint::CHECKPOINT_MGR
						.save(sub_arg, None, None)
					{
						Ok(cp) => {
							tui.commit_system_note(
								"checkpoint saved ✓",
								vec![Line::from(Span::styled(
									format!(
										"saved '{}' ({} files captured)",
										cp.name,
										cp.files.len()
									),
									Style::default().fg(TEXT_BODY),
								))],
							)?;
						}
						Err(e) => tui.commit_error(&format!("checkpoint save failed: {e}"))?,
					}
				}
				"restore" => {
					match crate::loop_v1::tools::checkpoint::CHECKPOINT_MGR.restore(sub_arg) {
						Ok((name, reverted)) => {
							tui.commit_system_note(
								"checkpoint restored ✓",
								vec![Line::from(Span::styled(
									format!(
										"restored '{name}' (reverted {} files)",
										reverted.len()
									),
									Style::default().fg(TEXT_BODY),
								))],
							)?;
						}
						Err(e) => {
							tui.commit_error(&format!("checkpoint restore failed: {e}"))?
						}
					}
				}
				"diff" => {
					match crate::loop_v1::tools::checkpoint::CHECKPOINT_MGR.diff(sub_arg) {
						Ok(diffs) => {
							let text = if diffs.is_empty() {
								"0 modifications relative to checkpoint ✓".to_string()
							} else {
								format!(
									"{} modified file(s):\n{}",
									diffs.len(),
									diffs.join("\n")
								)
							};
							tui.commit_system_note(
								"checkpoint diff",
								vec![Line::from(Span::styled(
									text,
									Style::default().fg(TEXT_BODY),
								))],
							)?;
						}
						Err(e) => tui.commit_error(&format!("checkpoint diff failed: {e}"))?,
					}
				}
				_ => {
					let list = crate::loop_v1::tools::checkpoint::CHECKPOINT_MGR.list();
					let lines: Vec<Line> = if list.is_empty() {
						vec![Line::from(Span::styled(
							"0 saved checkpoints",
							Style::default().fg(TEXT_MUTED),
						))]
					} else {
						list.iter()
							.map(|(name, count, note)| {
								let note_s = note
									.as_deref()
									.map(|n| format!(" — {n}"))
									.unwrap_or_default();
								Line::from(vec![
									Span::styled("• ", Style::default().fg(BRAND_CYAN)),
									Span::styled(name.clone(), Style::default().fg(TEXT_BODY)),
									Span::styled(
										format!(" ({count} files){note_s}"),
										Style::default().fg(TEXT_MUTED),
									),
								])
							})
							.collect()
					};
					tui.commit_system_note("workspace checkpoints", lines)?;
				}
			}
		}
		ParsedCommand::Diff(arg) => {
			let stat = arg.contains("stat");
			let target = if arg.is_empty() || arg == "stat" {
				None
			} else {
				Some(arg.replace("stat", "").trim().to_string())
			};
			let diff_args = crate::loop_v1::tools::diff::WorkspaceDiffArgs {
				path: None,
				stat: Some(stat),
				context: None,
				target,
			};
			match crate::loop_v1::tools::diff::workspace_diff_exec(diff_args).await {
				Ok(out) => {
					let lines: Vec<Line> = out
						.lines()
						.map(|l| {
							let style = if l.starts_with('+') && !l.starts_with("+++") {
								Style::default().fg(ACCENT_OK)
							} else if l.starts_with('-') && !l.starts_with("---") {
								Style::default().fg(ACCENT_WARN)
							} else if l.starts_with("@@") {
								Style::default().fg(BRAND_CYAN)
							} else {
								Style::default().fg(TEXT_MUTED)
							};
							Line::from(Span::styled(l.to_string(), style))
						})
						.collect();
					tui.commit_system_note("workspace diff", lines)?;
				}
				Err(e) => tui.commit_error(&format!("diff failed: {e}"))?,
			}
		}
		ParsedCommand::Verify(arg) => {
			let use_clippy = arg.contains("clippy");
			let filter = if arg.is_empty() || arg == "clippy" {
				None
			} else {
				Some(arg.replace("clippy", "").trim().to_string())
			};
			tui.commit_system_note(
				"running cargo verify...",
				vec![Line::from(Span::styled(
					"executing cargo fmt + check + test...",
					Style::default().fg(TEXT_DIM),
				))],
			)?;
			match crate::loop_v1::tools::cargo::cargo_verify(
				Some(true),
				Some(use_clippy),
				filter,
			)
			.await
			{
				Ok(out) => {
					let is_ok = out.contains("[workspace verified ✓]");
					let style = if is_ok {
						Style::default().fg(ACCENT_OK)
					} else {
						Style::default().fg(ACCENT_WARN)
					};
					let lines: Vec<Line> = out
						.lines()
						.map(|l| Line::from(Span::styled(l.to_string(), style)))
						.collect();
					tui.commit_system_note("verification result", lines)?;
				}
				Err(e) => tui.commit_error(&format!("verification failed: {e}"))?,
			}
		}
		ParsedCommand::Steer(arg) => {
			if arg.is_empty() {
				tui.commit_system_note(
					"steering usage",
					vec![
						Line::from(vec![
							Span::styled("usage: ", Style::default().fg(TEXT_MUTED)),
							Span::styled(
								"/steer <instructions>",
								Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
							),
						]),
						Line::from(Span::styled(
							"injects high-priority steering instructions into the active or next turn",
							Style::default().fg(TEXT_DIM),
						)),
					],
				)?;
				return Ok(SlashOutcome::Continue);
			} else {
				tui.commit_system_note(
					"steering directive injected",
					vec![
						Line::from(vec![
							Span::styled(
								"Directive: ",
								Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
							),
							Span::styled(arg.to_string(), Style::default().fg(TEXT_BRIGHT)),
						]),
						Line::from(Span::styled(
							"This directive takes immediate priority for orchestrator planning and delegation.",
							Style::default().fg(ACCENT_OK),
						)),
					],
				)?;
				return Ok(SlashOutcome::Steer(arg.to_string()));
			}
		}

		ParsedCommand::Tasks(arg) => return tasks::handle_tasks_command(arg, tui),

		ParsedCommand::Queue(arg) => {
			return tasks::handle_queue_command(arg, tui, queued_prompts);
		}

		ParsedCommand::Swarm(command, arg) => {
			// Convoys, worktrees and the Refinery all land through git. Outside a repository
			// there is nothing for these to act on.
			if !crate::loop_v1::swarm::worktree::workspace_is_git_repo() {
				tui.commit_error(&format!(
					"/{command} needs a git repository, and this directory is not in one"
				))?;
			} else {
				super::swarm_commands::handle_swarm_command(command, arg, tui).await?;
			}
		}

		ParsedCommand::Unknown(other) => {
			let close = crate::loop_v1::command_table::suggest(other);
			let hint = if close.is_empty() {
				"type `/help` for available commands".to_string()
			} else {
				let names: Vec<&str> = close.iter().take(3).map(|spec| spec.name).collect();
				format!("did you mean {}? `/help` lists them all", names.join(", "))
			};
			tui.commit_error(&format!("unknown command '{other}' — {hint}"))?;
		}
	}

	Ok(SlashOutcome::Continue)
}
