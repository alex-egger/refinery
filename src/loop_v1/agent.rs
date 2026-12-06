//! Interactive agent event loop coordinating user input, streaming turns, verification gates, and the TUI.
//!
//! Submodules:
//! - [`commands`]: Slash/ex-command dispatch (`/help`, `/v`, `/model`, `/tools`, `/s`, `/c`, `/clear`, `/q`)
//!   and turn-boundary-safe history compaction.
//! - [`turn`]: Streaming multi-turn state machine bridging `rig` events into live TUI previews
//!   and permanent terminal scrollback.
//! - [`context`]: Context-window watermark enforcement before each turn.
//! - [`events`]: Background subagent and swarm job event rendering/accounting.
//! - [`session`]: Shared slash-outcome, prompt-dispatch, and session-note helpers.
//! - [`verification`]: Unverified build-edit gate and follow-up prompt.

mod commands;
mod completion_feed;
mod context;
pub(crate) mod context_estimate;
mod events;
pub(crate) mod prune;
mod session;
mod swarm_commands;
mod swarm_jobs;
mod turn;
mod verification;

use std::{
	collections::HashSet,
	time::{Duration, Instant},
};

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use futures::future::select_all;
use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};
use rig::Agent;
use tokio::{runtime::Runtime, sync::mpsc, time};

use crate::{
	Result,
	loop_v1::{
		LOCAL_SYSTEM_PROMPT, SYSTEM_PROMPT,
		budget::GLOBAL_BUDGET,
		dotenv::{Env, Provider},
		local::LocalServer,
		mcp::McpBootEvent,
		mentions::shell_preamble,
		model::{ModelSpec, build_agent},
		session::{SessionScope, with_session_scope, with_session_scope_sync},
		swarm::{
			orchestrator_system_prompt,
			persistence::{self, RecoveryReport},
			swarm_config_snapshot, update_swarm_config,
			worktree::workspace_is_git_repo,
		},
		tools::workspace::workspace_root,
		tools::{
			ToolRegistry, native_count, workspace_display_name, workspace_unverified_count,
		},
		tui::{
			BootState, ComposerAction, InlineTui, KeyRoute, SessionId, StatusSnapshot,
			Verbosity,
			theme::{ACCENT_ERR, BRAND_CYAN, TEXT_BODY, TEXT_DIM, TEXT_MUTED},
		},
	},
};
use completion_feed::CompletionFeed;
use turn::{
	ActiveTurn, OwnShellOutcome, StreamErrorDisposition, TurnPollEvent, poll_active_turn,
};

/// Compose the orchestrator prompt from an explicit snapshot. Shared by startup, MCP schema
/// rebuilds, and `/model` switches so no path can drop the base or conditional Mayor contract.
fn compose_orchestrator_prompt(swarm: &crate::loop_v1::swarm::SwarmConfig) -> String {
	orchestrator_system_prompt(SYSTEM_PROMPT, swarm)
}

/// Read the live global snapshot at rebuild time: runtime `config mode` changes must survive
/// even when the startup `Env` is stale.
fn live_orchestrator_prompt() -> String {
	compose_orchestrator_prompt(&swarm_config_snapshot())
}

/// What the model is told before anything else. The model on this machine gets the short
/// contract: it cannot hold the full one and its tools at once. Any other model gets the full
/// one, minus the part about git when there is none.
fn session_prompt(env: &Env) -> String {
	session_prompt_for(env, workspace_is_git_repo())
}

/// What goes at the end of the prompt when the workspace is not inside a git repository.
const NO_GIT_SECTION: &str = "\n\n---\n# No git repository\nThis directory is not inside a git repository. `delegate_task`, `swarm_orchestrate` and `commit_host_patch` are not available here, and neither are convoys and the Refinery. Work with the file and shell tools directly.";

/// The same, with the question of the workspace answered.
fn session_prompt_for(env: &Env, git: bool) -> String {
	if env.provider == Provider::Local {
		return LOCAL_SYSTEM_PROMPT.to_string();
	}
	let mut prompt = live_orchestrator_prompt();
	// The skills installed for this workspace, and the ones loaded this run.
	prompt.push_str(&crate::loop_v1::skills::prompt_section(&workspace_root()));
	if !git {
		prompt.push_str(NO_GIT_SECTION);
	}
	prompt
}

/// Every agent rebuild goes through this one composition path.
fn build_with_live_prompt(env: &Env, model: &ModelSpec, registry: &ToolRegistry) -> Agent {
	build_agent(env, model, &session_prompt(env), registry.server.clone())
}

/// Top-level runtime harness owning the configured [`rig::Agent`] and [`ToolRegistry`].
pub struct AgentLoop {
	env: Env,
	/// Concise startup report from durable Convoy state recovery (shown once in the TUI).
	recovery_report: Option<RecoveryReport>,
	active_model: ModelSpec,
	agent: Agent,
	registry: ToolRegistry,
	/// The model server this session started, stopped when the session ends.
	local_server: Option<LocalServer>,
}

impl AgentLoop {
	/// Initialize Convoy persistence from the workspace without running the full TUI.
	#[allow(private_interfaces)]
	pub fn initialize_from_workspace() -> Result<RecoveryReport> {
		#[cfg(test)]
		{
			let report = persistence::initialize_from_workspace().unwrap_or_default();
			if let Ok(env) = Env::new() {
				GLOBAL_BUDGET.replace_config(env.budget.clone());
				update_swarm_config(|config| *config = env.swarm.clone());
			}
			Ok(report)
		}
		#[cfg(not(test))]
		{
			// Outside a git repository there is no convoy state to recover. Convoys, worktrees and
			// the Refinery are off for the session; the tools that need them are not offered.
			let recovery_report = if workspace_is_git_repo() {
				persistence::initialize_from_workspace().map_err(|e| {
					crate::AnyError::from(format!(
						"convoy persistence initialization failed: {e}. Fix the snapshot/lock issue before launching workers."
					))
				})?
			} else {
				RecoveryReport::default()
			};
			if let Ok(env) = Env::new() {
				GLOBAL_BUDGET.replace_config(env.budget.clone());
				update_swarm_config(|config| *config = env.swarm.clone());
			}
			Ok(recovery_report)
		}
	}

	async fn from_env(
		env: Env,
		progress_tx: Option<mpsc::UnboundedSender<McpBootEvent>>,
	) -> Result<Self> {
		GLOBAL_BUDGET.replace_config(env.budget.clone());
		// Whether the memory file is kept, read once from the configuration.
		crate::loop_v1::memory::configure(&env);
		// What an image can be drawn with: read before the model is told which tools it has.
		crate::loop_v1::image::configure(&env);
		// The keys the lookups can use, named and never printed.
		crate::loop_v1::keys::configure(&env);
		// What a picture of the workspace is asked of: read once, the way the keys are.
		crate::loop_v1::tools::image_read::configure(&env);
		// With no provider key the model on this machine serves the session. Starting it can take
		// a while the first time, so it happens under the splash.
		let local_server = match env.provider {
			Provider::Local => Some(LocalServer::start().await?),
			_ => None,
		};
		// Fail before any worker can launch if the snapshot is corrupt or the repo is locked by
		// another harness process; memory-only operation is never treated as durable.
		let git = workspace_is_git_repo();
		let recovery_report = Self::initialize_from_workspace()?;
		update_swarm_config(|config| *config = env.swarm.clone());
		prune::GLOBAL_COMPACTION.replace(env.compaction.clone());
		let registry = if env.mcp.lazy {
			ToolRegistry::new_lazy(env.effective_mcp_servers())
		} else {
			ToolRegistry::new_with_progress(env.effective_mcp_servers(), progress_tx).await?
		};
		let root_mcp = &env.swarm.root_mcp_exposure;
		if !env.mcp.lazy && !root_mcp.is_empty() {
			crate::loop_v1::mcp::validate_root_mcp_selectors(root_mcp)?;
		}
		crate::loop_v1::mcp::set_root_mcp_exposure(root_mcp.clone());
		let active_model = env.model.clone();
		let agent = build_with_live_prompt(&env, &active_model, &registry);

		Ok(Self {
			env,
			recovery_report: git.then_some(recovery_report),
			active_model,
			agent,
			registry,
			local_server,
		})
	}

	/// The other way: stop servers and rebuild the agent without their tools.
	async fn off_mcp(&mut self, target: &str) -> Result<String> {
		let summary = self.registry.forget_mcp(target).await?;
		let root_mcp = &self.env.swarm.root_mcp_exposure;
		if !root_mcp.is_empty() {
			crate::loop_v1::mcp::validate_root_mcp_selectors(root_mcp).map_err(|error| {
				format!("{error}; run /mcp on * after configuring the missing server")
			})?;
		}
		self.registry.rebuild_root_server();
		self.agent = build_with_live_prompt(&self.env, &self.active_model, &self.registry);
		let mut line = format!("stopped {}", summary.stopped.join(", "));
		if !summary.stalled.is_empty() {
			line.push_str(&format!(
				"; did not close in time: {}",
				summary.stalled.join(", ")
			));
		}
		Ok(line)
	}

	async fn discover_mcp(&mut self, target: &str) -> Result<String> {
		let summary = self.registry.discover_mcp(target).await?;
		let root_mcp = &self.env.swarm.root_mcp_exposure;
		if !root_mcp.is_empty() {
			crate::loop_v1::mcp::validate_root_mcp_selectors(root_mcp).map_err(|error| {
				format!("{error}; run /mcp discover * after configuring the missing server")
			})?;
		}
		self.registry.rebuild_root_server();
		self.agent = build_with_live_prompt(&self.env, &self.active_model, &self.registry);
		Ok(format!(
			"attempted {} server(s) · connected {} · discovered {} tool schema(s)",
			summary.attempted, summary.connected, summary.tools
		))
	}

	/// Launch the Tokio runtime, animate the live subsystem boot screen, and run the interactive TUI.
	pub fn run() -> Result<()> {
		let rt = Runtime::new()?;
		rt.block_on(async {
			// Validate the configuration before entering raw mode so config errors exit cleanly.
			let env = Env::new()?;
			let mut tui = InlineTui::new()?;
			let mut term_rx = tui.spawn_event_reader();

			let workspace_name = workspace_display_name();
			let mut boot_state = BootState::new(
				env.model.to_string(),
				env.provider_line(),
				workspace_name.clone(),
				if env.mcp.lazy {
					&[]
				} else {
					env.effective_mcp_servers()
				},
			);
			let (mcp_tx, mut mcp_rx) = mpsc::unbounded_channel();

			let boot_start = std::time::Instant::now();
			let mut boot_tick = time::interval(Duration::from_millis(33));
			boot_tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);

			let init_fut = Self::from_env(env, Some(mcp_tx));
			tokio::pin!(init_fut);
			let mut initialized: Option<Self> = None;

			while !boot_state.is_complete() {
				tui.draw_boot(&boot_state, boot_start.elapsed())?;

				tokio::select! {
					res = &mut init_fut, if initialized.is_none() => {
						initialized = Some(res?);
						boot_state.mark_agent_ready();
					}
					Some(mcp_ev) = mcp_rx.recv() => {
						boot_state.apply_event(mcp_ev);
					}
					maybe_ev = term_rx.recv() => {
						let Some(ev) = maybe_ev else {
							return Ok(());
						};
						match ev {
							Event::Resize(_, _) => tui.handle_resize(),
							Event::Key(key) if key.kind != KeyEventKind::Release => {
								if key.code == KeyCode::Char('c')
									&& key.modifiers.contains(KeyModifiers::CONTROL)
								{
									return Ok(());
								}
								if initialized.is_some() {
									break;
								}
							}
							_ => {}
						}
					}
					_ = boot_tick.tick() => {
						tui.step_tick();
						boot_state.step();
					}
				}
			}

			let Some(agent_loop) = initialized else {
				return Ok(());
			};
			// The splash holds the screen for its own minimum; the card reports the real wait.
			let ready_in = boot_state
				.ready_in()
				.unwrap_or_else(|| boot_start.elapsed());
			agent_loop
				.run_tui(tui, term_rx, &workspace_name, ready_in)
				.await
		})
	}

	async fn run_tui(
		mut self,
		mut tui: InlineTui,
		mut term_rx: mpsc::UnboundedReceiver<Event>,
		workspace_name: &str,
		boot_elapsed: Duration,
	) -> Result<()> {
		let mut tool_names = self.registry.active_tool_names(&self.active_model);
		tool_names.sort();
		// The card counts what this session's model can call, not everything that is mounted.
		let native_active = native_count(&tool_names);

		tui.commit_banner(
			workspace_name,
			self.active_model.as_str(),
			&self.env.provider_line(),
			native_active,
			tool_names.len(),
			&self.registry.mcp_connected,
			&self.registry.warnings,
			boot_elapsed,
		)?;
		if self.env.mcp.lazy {
			tui.commit_system_note(
				"mcp is off",
				vec![Line::from(
					"nothing was started; /mcp lists the servers and /mcp on [server|*] starts one",
				)],
			)?;
		}
		if self.env.provider == Provider::Local {
			let server = if self
				.local_server
				.as_ref()
				.is_some_and(LocalServer::started_here)
			{
				"started for this session"
			} else {
				"already running"
			};
			tui.commit_system_note(
				"local model",
				vec![Line::from(format!(
					"Liquid LFM2.5-1.2B-Instruct on mistral.rs, {server} · seven tools · a prompt takes a few seconds"
				))],
			)?;
		}
		if !workspace_is_git_repo() {
			tui.commit_system_note(
				"no git repository",
				vec![Line::from(
					"convoys, worktrees and the refinery are off here; the file tools work as usual",
				)],
			)?;
		}
		// Nothing the model can call runs on its word, so the first prompt should not surprise.
		tui.commit_system_note(
			"permissions",
			vec![
				Line::from(
					"every tool asks before it runs: a read, a write, a command, another agent",
				),
				Line::from(
					"y allows it once · a allows that tool for the rest of this run · n or esc refuses it",
				),
				Line::from("/permissions answers up front, for one tool or a whole class"),
			],
		)?;
		// The memory file is off when the configuration says so, and this is the one time it
		// says why. A file that fails to open says so on the first prompt.
		if let Some(reason) = crate::loop_v1::memory::take_notice() {
			tui.commit_system_note("memory", vec![Line::from(reason)])?;
		}
		if let Some(report) = self.recovery_report.take() {
			let health_error = persistence::health_error();
			if report.is_quiet() && health_error.is_none() {
				tui.commit_note_line(
					"convoy state",
					vec![
						Span::styled(
							if report.fresh { "fresh" } else { "durable" },
							Style::default().fg(TEXT_MUTED),
						),
						Span::styled(" · 0 convoys · ", Style::default().fg(TEXT_MUTED)),
						Span::styled("/convoy list", Style::default().fg(TEXT_BODY)),
					],
				)?;
			} else {
				let mut lines: Vec<Line> = report
					.tui_lines()
					.into_iter()
					.map(|text| {
						Line::from(Span::styled(text, Style::default().fg(TEXT_MUTED)))
					})
					.collect();
				if let Some(error) = health_error {
					lines.push(Line::from(Span::styled(
						format!("[convoy persistence failure: {error}]"),
						Style::default().fg(ACCENT_ERR),
					)));
				}
				tui.commit_system_note("convoy state recovery", lines)?;
			}
		}

		let (swarm_job_tx, mut swarm_job_rx) =
			mpsc::unbounded_channel::<swarm_commands::SwarmJobMessage>();
		let swarm_session = swarm_commands::set_job_sink(swarm_job_tx);

		// Persistent, lifetime-free tab state survives every model rebuild. Turns borrowing
		// `self.agent` are created in a narrower scope inside the outer model loop below.
		let mut sessions = vec![session::SessionState::new(
			session::MAIN_SESSION_ID,
			"main",
			self.env.verbosity,
		)];
		tui.ensure_output_session(session::MAIN_SESSION_ID);
		tui.set_output_session(session::MAIN_SESSION_ID);
		let mut subagent_stream_open = true;
		let mut closed_stream_resync: Option<events::ClosedStreamResync> = None;
		// Tool calls ask the user before they run. The TUI is the only one that may answer.
		use crate::loop_v1::tools::approval::{
			ApprovalEvent, pending_approvals, resolve_approval, set_approval_listener,
			subscribe_approvals,
		};
		let mut approval_rx = subscribe_approvals();
		let mut approvals_open = true;
		set_approval_listener(true);
		let mut pending_model_switch: Option<ModelSpec> = None;
		let mut pending_mcp: Option<session::McpToggle> = None;
		let mut dirty = true;
		let mut stream_dirty = false;
		let mut completion = CompletionFeed::default();

		let mut frame_timer = time::interval(Duration::from_millis(33));
		frame_timer.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
		let mut subagent_events = crate::loop_v1::tools::delegate::subscribe_subagent_events();
		// The watches that are due run on their own tick, in a task, and land as a card. `0`
		// turns the tick off, so the interval exists only when one is wanted; the first tick of
		// an interval is immediate, and the first look waits the interval out instead.
		let mut watch_tick = (self.env.watch.interval_minutes > 0).then(|| {
			let mut tick = time::interval(Duration::from_secs(
				u64::from(self.env.watch.interval_minutes) * 60,
			));
			tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
			tick
		});
		let mut watch_first_tick = watch_tick.is_some();
		let (watch_tx, mut watch_rx) = mpsc::unbounded_channel::<String>();

		'session: loop {
			if let Some(toggle) = pending_mcp.take() {
				let (title, working, result) = match toggle {
					session::McpToggle::On(target) => (
						"mcp on",
						Some(format!(
							"connecting {target}; waiting for real tool schemas"
						)),
						self.discover_mcp(&target).await,
					),
					session::McpToggle::Off(target) => {
						("mcp off", None, self.off_mcp(&target).await)
					}
				};
				if let Some(working) = working {
					tui.commit_system_note(title, vec![Line::from(working)])?;
				}
				match result {
					Ok(summary) => tui.commit_system_note(title, vec![Line::from(summary)])?,
					Err(error) => tui.commit_error(&format!("{title} failed: {error}"))?,
				}
				tool_names = self.registry.active_tool_names(&self.active_model);
				tool_names.sort();
				dirty = true;
			}

			// A skill was loaded while a turn ran. Once no turn is active the agent is built again,
			// and the skill is in the instructions from then on.
			if crate::loop_v1::skills::take_rebuild_request() {
				self.agent =
					build_with_live_prompt(&self.env, &self.active_model, &self.registry);
				dirty = true;
			}

			if let Some(new_model) = pending_model_switch.take() {
				// The previous iteration's SessionTurn vector is empty and dropped before this
				// mutable rebuild. No stream can retain a borrow of the old agent.
				self.agent = build_with_live_prompt(&self.env, &new_model, &self.registry);
				self.active_model = new_model.clone();
				tool_names = self.registry.active_tool_names(&self.active_model);
				tool_names.sort();
				let active_id = tui.workbench().active_id();
				tui.set_output_session(active_id);
				tui.commit_system_note(
					"model updated",
					vec![Line::from(vec![
						Span::styled(
							"switched active model to ",
							Style::default().fg(TEXT_BODY),
						),
						Span::styled(
							new_model.to_string(),
							Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
						),
					])],
				)?;
				dirty = true;
			}

			let mut active_turns: Vec<SessionTurn<'_>> = Vec::new();

			loop {
				// A model is global. Stop starting work under the old model and wait for every
				// tab, not merely the visible one, before rebuilding the agent.
				if (pending_model_switch.is_some()
					|| pending_mcp.is_some()
					|| crate::loop_v1::skills::rebuild_requested())
					&& active_turns.is_empty()
				{
					break;
				}

				start_queued_turns(
					&self.agent,
					&mut tui,
					&mut sessions,
					&mut active_turns,
					pending_model_switch.is_some() || pending_mcp.is_some(),
				)?;
				sync_tab_metadata(&mut tui, &sessions, &active_turns);

				// Memory stopped recording during a turn. It says so once, when it happens.
				if let Some(reason) = crate::loop_v1::memory::take_notice() {
					tui.commit_system_note(
						"memory",
						vec![Line::from(Span::styled(
							reason,
							Style::default().fg(ACCENT_ERR),
						))],
					)?;
					dirty = true;
				}

				if dirty {
					draw_active_session(
						&mut tui,
						&sessions,
						&active_turns,
						workspace_name,
						self.active_model.as_str(),
						tool_names.len(),
					)?;
					dirty = false;
				}

				tokio::select! {
					biased;
					maybe_sub = subagent_events.recv(), if subagent_stream_open => {
						match maybe_sub {
							Ok(notif) => {
								route_subagent_notification(notif, &mut tui, &mut sessions)?;
								dirty = true;
							}
							Err(error) => {
								let active_id = tui.workbench().active_id();
								tui.set_output_session(active_id);
								subagent_stream_open = events::handle_subagent_stream_error(error, &mut tui)?;
								for state in &mut sessions {
									events::resync_background_wakeups(
										state.id,
										&mut state.pending_bg_wakeups,
										&state.announced_bg_wakeups,
									);
								}
								dirty = true;
								if !subagent_stream_open {
									closed_stream_resync =
										Some(events::ClosedStreamResync::started(Instant::now()));
								}
							}
						}
					}

					maybe_approval = approval_rx.recv(), if approvals_open => {
						match maybe_approval {
							Ok(ApprovalEvent::Requested(request)) => {
								tui.workbench_mut().push_approval(request);
							}
							Ok(ApprovalEvent::Resolved {
								request_id,
								session_id,
							}) => {
								tui.workbench_mut().resolve_approval(session_id, request_id);
							}
							// An event went missing: take the broker's word for what is pending.
							Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
								tui.workbench_mut().sync_approvals(pending_approvals());
							}
							Err(tokio::sync::broadcast::error::RecvError::Closed) => {
								approvals_open = false;
							}
						}
						dirty = true;
					}

					Some(job) = swarm_job_rx.recv() => {
						let origin = session::origin_session_id(job.interactive_session);
						if job.session == swarm_session {
							if sessions.iter().any(|state| state.id == origin) {
								tui.set_output_session(origin);
								let (tokens, cost) = events::handle_swarm_job(&mut tui, job, swarm_session)?;
							if let Some(state) = sessions.iter_mut().find(|state| state.id == origin) {
								state.record_usage(tokens, cost);
							}
								mark_unread_if_background(&mut tui, origin);
							} else {
								let active_id = tui.workbench().active_id();
								tui.set_output_session(active_id);
								tui.commit_error(&format!(
									"discarded a late swarm result for closed tab #{origin}"
								))?;
							}
						}
						swarm_commands::prune_job_handles();
						dirty = true;
					}

					_ = async {
						watch_tick.as_mut().expect("guarded").tick().await
					}, if watch_tick.is_some() => {
						if watch_first_tick {
							watch_first_tick = false;
						} else if let Some(store) = crate::loop_v1::memory::open_store() {
							// Nothing runs while no memory file is open or no watch exists, and a
							// run that is already going is not started twice.
							let sender = watch_tx.clone();
							tokio::spawn(async move {
								if let Some(card) =
									crate::loop_v1::tools::watch::run_due_card(store).await
								{
									let _ = sender.send(card);
								}
							});
						}
					}

					Some(card) = watch_rx.recv() => {
						tui.set_output_session(tui.workbench().active_id());
						tui.commit_system_note(
							"watch",
							card.lines().map(|line| Line::from(line.to_string())).collect(),
						)?;
						dirty = true;
					}

					maybe_ev = term_rx.recv() => {
						let Some(ev) = maybe_ev else {
							break 'session;
						};
						match ev {
							Event::Resize(_, _) => {
								tui.handle_resize();
								dirty = true;
							}
							Event::Paste(pasted) => {
								if tui.workbench().palette().open {
									let palette = tui.workbench_mut().palette_mut();
									palette.query.insert_str(palette.query_cursor, &pasted);
									palette.query_cursor += pasted.len();
									palette.selection = 0;
								} else if let Some(index) = active_session_index(&tui, &sessions) {
									sessions[index].composer.insert_paste(&pasted);
								}
								dirty = true;
							}
							Event::Key(key) if key.kind != KeyEventKind::Release => {
								dirty = true;
								match tui.workbench_mut().route_key(key) {
									KeyRoute::Consumed => {}
									KeyRoute::Action(action) => {
										// Encode once, then let Workbench::handle_command apply the action
										// once through the same guarded path as typed slash commands.
										if let crate::loop_v1::tui::WorkbenchAction::Approval {
											session_id,
											request_id,
											decision,
										} = &action
											// The call is waiting on this and runs or refuses from here.
											&& let Err(error) =
												resolve_approval(*session_id, *request_id, *decision)
										{
											tui.commit_error(&format!("approval: {error}"))?;
										}
										if let Some(command) = action.as_command()
											&& dispatch_command(
												&command,
												&self.agent,
												&mut tui,
												&mut sessions,
												&mut active_turns,
												&self.active_model,
												self.env.provider,
												&tool_names,
												&self.registry.mcp_connected,
												&self.registry.mcp_stopped(),
												&mut pending_model_switch,
												&mut pending_mcp,
											).await? == session::SessionAction::Quit
										{
											break 'session;
										}
									}
									KeyRoute::Ignored => {
										let Some(session_index) = active_session_index(&tui, &sessions) else {
											continue;
										};
										let active_id = sessions[session_index].id;
										let was_empty = sessions[session_index].composer.is_empty();
										match sessions[session_index].composer.handle_key(key) {
											ComposerAction::None => {}
											ComposerAction::Command(cmd) => {
												if dispatch_command(
													&cmd,
													&self.agent,
													&mut tui,
													&mut sessions,
													&mut active_turns,
													&self.active_model,
													self.env.provider,
													&tool_names,
													&self.registry.mcp_connected,
													&self.registry.mcp_stopped(),
													&mut pending_model_switch,
													&mut pending_mcp,
												).await? == session::SessionAction::Quit
												{
													break 'session;
												}
											}
											ComposerAction::Submit(input) => {
												if input.starts_with('/') {
													if dispatch_command(
														&input,
														&self.agent,
														&mut tui,
														&mut sessions,
														&mut active_turns,
														&self.active_model,
														self.env.provider,
														&tool_names,
														&self.registry.mcp_connected,
														&self.registry.mcp_stopped(),
														&mut pending_model_switch,
														&mut pending_mcp,
													).await? == session::SessionAction::Quit
													{
														break 'session;
													}
												} else {
													recall_for_first_prompt(
														&input,
														&mut tui,
														&mut sessions,
													)
													.await?;
													submit_prompt(
														input,
														&self.agent,
														&mut tui,
														&mut sessions,
														&mut active_turns,
														pending_model_switch.is_some() || pending_mcp.is_some(),
													)?;
												}
											}
											ComposerAction::RetryNow => {
												retry_active_turn(&mut tui, &mut active_turns, active_id);
											}
											ComposerAction::CancelStream => {
												cancel_active_turn(&mut tui, &mut sessions, &mut active_turns, active_id)?;
											}
											ComposerAction::Interrupt => {
												if !cancel_active_turn(
													&mut tui,
													&mut sessions,
													&mut active_turns,
													active_id,
												)? {
													if !was_empty {
														if let Some(index) = active_session_index(&tui, &sessions) {
															sessions[index].composer.clear();
														}
													} else {
														break 'session;
													}
												}
											}
											ComposerAction::Exit => break 'session,
										}
									}
								}
							}
							_ => {}
						}
					}

					(turn_index, _, turn_ev) = poll_session_turns(&mut active_turns), if !active_turns.is_empty() => {
						handle_turn_poll(
							turn_index,
							turn_ev,
							&mut tui,
							&mut sessions,
							&mut active_turns,
							&mut dirty,
							&mut stream_dirty,
						)?;
					}

					_ = frame_timer.tick() => {
						// `@` and `$ ` in the composer offer the files of the workspace, read over on a
						// thread, and the last commands run.
						let active_id = tui.workbench().active_id();
						let active = sessions.iter().find(|state| state.id == active_id);
						let list_open = active.is_some_and(|state| state.composer.completion_open());
						if let Some(scope) = active.map(|state| state.scope.clone())
							&& (list_open || !completion.walked())
						{
							completion.walk_if_stale(with_session_scope_sync(scope, workspace_root));
						}
						if let Some(sources) = completion.take_fresh() {
							for state in &mut sessions {
								state.composer.set_sources(sources.clone());
							}
							dirty = true;
						}
						// An image being drawn says what it is doing: a model being fetched, then
						// the draw.
						for note in crate::loop_v1::image::take_notes() {
							tui.commit_note_line(
								"image",
								vec![Span::styled(note, Style::default().fg(TEXT_DIM))],
							)?;
							dirty = true;
						}
						if !subagent_stream_open
							&& closed_stream_resync.as_mut().is_some_and(|tracker| {
								tracker.poll_resync(
									Instant::now(),
									crate::loop_v1::tools::delegate::active_subagent_count(),
									crate::loop_v1::tools::delegate::queued_subagent_count(),
								)
							})
						{
							for state in &mut sessions {
								events::resync_background_wakeups(
									state.id,
									&mut state.pending_bg_wakeups,
									&state.announced_bg_wakeups,
								);
							}
							dirty = true;
						}
						for session_turn in &mut active_turns {
							session_turn.turn.tick_backoff_countdown();
						}
						if !active_turns.is_empty() {
							tui.step_tick();
							dirty = true;
							stream_dirty = false;
						} else if stream_dirty {
							dirty = true;
							stream_dirty = false;
						} else if tui.idle_frame_due() {
							// Nothing is streaming: Ember still blinks and follows the caret.
							tui.step_tick();
							dirty = true;
						}
					}
				}
			}
		}

		// Anything still waiting is refused on the way out.
		set_approval_listener(false);
		swarm_commands::clear_job_sink();
		let _ = swarm_commands::shutdown_swarm_jobs(Duration::from_secs(2)).await;
		let _ =
			crate::loop_v1::tools::delegate::shutdown_subagents(Duration::from_secs(2)).await;
		let _ = self.registry.shutdown().await;

		let message_count = sessions.iter().map(|state| state.messages.len()).sum();
		let session_tokens = sessions.iter().map(|state| state.session_tokens).sum();
		let session_cost = sessions.iter().map(|state| state.session_cost).sum();
		let active_id = tui.workbench().active_id();
		tui.set_output_session(active_id);
		if sessions.len() > 1 {
			tui.commit_system_note(
				"multi-tab accounting",
				vec![Line::from(format!(
					"aggregate totals across {} live tabs",
					sessions.len()
				))],
			)?;
		}
		session::commit_session_summary(
			&mut tui,
			message_count,
			session_tokens,
			session_cost,
		)?;

		Ok(())
	}
}

/// One running turn and the scope of the tab that started it. The payload is generic so the
/// scope-attribution logic used by cancellation can be regression-tested with inert turns
/// (no live provider stream required).
struct ScopedTurn<T> {
	session_id: SessionId,
	scope: SessionScope,
	turn: T,
}

/// Concrete event-loop turn entry: a scoped turn backed by a streaming provider turn.
type SessionTurn<'a> = ScopedTurn<ActiveTurn<'a>>;

fn active_session_index(tui: &InlineTui, sessions: &[session::SessionState]) -> Option<usize> {
	let active = tui.workbench().active_id();
	sessions.iter().position(|state| state.id == active)
}

fn turn_index<T>(turns: &[ScopedTurn<T>], session_id: SessionId) -> Option<usize> {
	turns
		.iter()
		.position(|session_turn| session_turn.session_id == session_id)
}

/// Remove the turn owned by `session_id` and return it together with **its own** scope.
///
/// The scope must come from the removed entry. Reading `turns[index]` after `Vec::remove`
/// attributes the surviving successor's scope to the cancelled tab, and panics with an
/// out-of-bounds index when the cancelled turn was the only or last one.
fn remove_turn_with_own_scope<T>(
	turns: &mut Vec<ScopedTurn<T>>,
	session_id: SessionId,
) -> Option<(ScopedTurn<T>, SessionScope)> {
	let index = turn_index(turns, session_id)?;
	let removed = turns.remove(index);
	let scope = removed.scope.clone();
	Some((removed, scope))
}

fn take_session_turn<'a>(
	turns: &mut Vec<SessionTurn<'a>>,
	session_id: SessionId,
) -> Option<ActiveTurn<'a>> {
	turn_index(turns, session_id).map(|index| turns.remove(index).turn)
}

fn restore_session_turn<'a>(
	turns: &mut Vec<SessionTurn<'a>>,
	session_id: SessionId,
	scope: Option<SessionScope>,
	turn: &mut Option<ActiveTurn<'a>>,
) {
	if let (Some(turn), Some(scope)) = (turn.take(), scope) {
		turns.push(SessionTurn {
			session_id,
			scope,
			turn,
		});
	}
}

/// Count a turn that ended in a tab that is not the one on screen, so its `+n` is the number of
/// turns that finished there since it was last looked at. What lands while a turn runs (a call
/// asking, a block committed) is not counted: the tab's `▶` says a turn is on.
fn mark_unread_if_background(tui: &mut InlineTui, session_id: SessionId) {
	if tui.workbench().active_id() != session_id {
		tui.workbench_mut().mark_unread(session_id);
	}
}

fn sync_workbench_sessions(
	tui: &mut InlineTui,
	sessions: &mut Vec<session::SessionState>,
	inherited_verbosity: Verbosity,
) {
	let tabs: Vec<(SessionId, String)> = tui
		.workbench()
		.tabs()
		.iter()
		.map(|tab| (tab.id, tab.title.clone()))
		.collect();
	for (id, title) in tabs {
		if let Some(state) = sessions.iter_mut().find(|state| state.id == id) {
			state.title = title;
		} else {
			sessions.push(session::SessionState::new(id, title, inherited_verbosity));
			tui.ensure_output_session(id);
		}
	}
}

fn sync_tab_metadata(
	tui: &mut InlineTui,
	sessions: &[session::SessionState],
	turns: &[SessionTurn<'_>],
) {
	let running: HashSet<SessionId> = turns
		.iter()
		.map(|session_turn| session_turn.session_id)
		.collect();
	for state in sessions {
		tui.workbench_mut()
			.set_running(state.id, running.contains(&state.id));
		tui.workbench_mut()
			.set_queued(state.id, state.queued_prompts.len());
		tui.workbench_mut()
			.set_draft(state.id, !state.composer.is_empty());
	}
}

fn commit_tab_list(tui: &mut InlineTui) -> Result<()> {
	let active = tui.workbench().active_id();
	let lines = tui
		.workbench()
		.tabs()
		.iter()
		.map(|tab| {
			let marker = if tab.id == active { "*" } else { " " };
			let running = if tab.running { " running" } else { "" };
			let unread = if tab.unread > 0 {
				format!(" · {} unread", tab.unread)
			} else {
				String::new()
			};
			Line::from(format!(
				"{marker} #{} {}{} · {} queued · draft {}{unread}",
				tab.id,
				tab.title,
				running,
				tab.queued,
				if tab.has_draft { "yes" } else { "no" },
			))
		})
		.collect();
	tui.commit_system_note("workbench tabs (/tab switch <id>)", lines)
}

/// Handle Workbench commands before the ordinary slash dispatcher. Returns false only when the
/// command is not a Workbench verb. Close is validated before Workbench can remove any state.
fn try_handle_workbench_command(
	raw: &str,
	tui: &mut InlineTui,
	sessions: &mut Vec<session::SessionState>,
	turns: &mut Vec<SessionTurn<'_>>,
) -> Result<bool> {
	let before_active = tui.workbench().active_id();
	let before_output = tui.output_session();
	let before_len = tui.workbench().tabs().len();
	let inherited_verbosity = sessions
		.iter()
		.find(|state| state.id == before_active)
		.map(|state| state.verbosity)
		.unwrap_or_default();
	tui.set_output_session(before_active);

	let close_target = match session::tab_close_target(raw, before_active) {
		Some(Ok(target)) => Some(target),
		Some(Err(error)) => {
			tui.commit_error(&error)?;
			return Ok(true);
		}
		None => None,
	};
	if let Some(target) = close_target {
		let Some(index) = sessions.iter().position(|state| state.id == target) else {
			tui.commit_error(&format!("cannot close unknown tab #{target}"))?;
			return Ok(true);
		};
		let (active, queued, _) = session::subagent_counts_for_session(target);
		let reason = sessions[index].close_block_reason(
			sessions.len() <= 1,
			turn_index(turns, target).is_some(),
			active,
			queued,
			swarm_commands::session_has_live_swarm_jobs(target),
		);
		if let Some(reason) = reason {
			tui.commit_system_note(
				"tab close refused",
				vec![Line::from(format!(
					"tab #{target} is still in use: {reason}"
				))],
			)?;
			return Ok(true);
		}
	}

	if !tui.workbench_mut().handle_command(raw) {
		return Ok(false);
	}

	if let Some(target) = close_target
		&& !tui.workbench().tabs().iter().any(|tab| tab.id == target)
	{
		// Workbench's internal close is the single applied action. Only after it succeeds do
		// we remove the corresponding persistent state and transcript.
		if target != before_active
			&& tui
				.workbench()
				.tabs()
				.iter()
				.any(|tab| tab.id == before_active)
		{
			tui.workbench_mut().select(before_active);
		}
		if let Some(index) = sessions.iter().position(|state| state.id == target) {
			sessions.remove(index);
		}
		tui.remove_output_session(target);
	}

	sync_workbench_sessions(tui, sessions, inherited_verbosity);
	let after_active = tui.workbench().active_id();
	if before_output != after_active || tui.output_session() != after_active {
		tui.set_output_session(after_active);
	}
	if session::is_tab_new_command(raw) && tui.workbench().tabs().len() == before_len {
		tui.commit_error("could not create tab: the Workbench tab limit has been reached")?;
	}
	if session::is_tab_list_command(raw) {
		sync_tab_metadata(tui, sessions, turns);
		tui.set_output_session(after_active);
		commit_tab_list(tui)?;
	}
	Ok(true)
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_command<'a>(
	raw: &str,
	agent: &'a Agent,
	tui: &mut InlineTui,
	sessions: &mut Vec<session::SessionState>,
	turns: &mut Vec<SessionTurn<'a>>,
	current_model: &ModelSpec,
	provider: Provider,
	tool_names: &[String],
	mcp_connected: &[(String, usize)],
	mcp_stopped: &[String],
	pending_model_switch: &mut Option<ModelSpec>,
	pending_mcp: &mut Option<session::McpToggle>,
) -> Result<session::SessionAction> {
	let active_id = tui.workbench().active_id();
	tui.set_output_session(active_id);
	if try_handle_workbench_command(raw, tui, sessions, turns)? {
		return Ok(session::SessionAction::Continue);
	}

	// Existing command helpers operate on one Option. Temporarily move only the visible tab's
	// turn out of the vector, then restore it on both success and error without cancellation.
	let mut active_turn = take_session_turn(turns, active_id);
	let active_scope = sessions
		.iter()
		.find(|state| state.id == active_id)
		.map(|state| state.scope.clone());
	let other_turns_active = !turns.is_empty();
	let result = if let Some(index) = sessions.iter().position(|state| state.id == active_id) {
		let state = &mut sessions[index];
		with_session_scope(
			state.scope.clone(),
			session::handle_command_input(
				raw,
				agent,
				tui,
				&mut state.messages,
				&mut state.verbosity,
				current_model,
				provider,
				tool_names,
				mcp_connected,
				mcp_stopped,
				&mut state.composer,
				&mut state.queued_prompts,
				pending_model_switch,
				other_turns_active,
				&mut active_turn,
			),
		)
		.await
	} else {
		Ok(session::SessionAction::Continue)
	};
	restore_session_turn(turns, active_id, active_scope, &mut active_turn);
	match result {
		Ok(session::SessionAction::DiscoverMcp(target)) => {
			*pending_mcp = Some(session::McpToggle::On(target));
			Ok(session::SessionAction::Continue)
		}
		Ok(session::SessionAction::OffMcp(target)) => {
			*pending_mcp = Some(session::McpToggle::Off(target));
			Ok(session::SessionAction::Continue)
		}
		other => other,
	}
}

fn submit_prompt<'a>(
	input: String,
	agent: &'a Agent,
	tui: &mut InlineTui,
	sessions: &mut [session::SessionState],
	turns: &mut Vec<SessionTurn<'a>>,
	model_switch_pending: bool,
) -> Result<()> {
	let active_id = tui.workbench().active_id();
	tui.set_output_session(active_id);
	let mut active_turn = take_session_turn(turns, active_id);
	let active_scope = sessions
		.iter()
		.find(|state| state.id == active_id)
		.map(|state| state.scope.clone());
	let result = if let Some(index) = sessions.iter().position(|state| state.id == active_id) {
		let state = &mut sessions[index];
		state.auto_verify_used = false;
		// A tab is named after the first prompt typed into it, unless it was named when made.
		if tui.workbench_mut().title_from_prompt(active_id, &input) {
			state.title = tui.workbench().active().title.clone();
		}
		let Some(input) = state.prompt_or_queue_for_model_switch(
			input,
			model_switch_pending && active_turn.is_none(),
		) else {
			return Ok(());
		};
		with_session_scope_sync(state.scope.clone(), || {
			session::enqueue_or_start(
				input,
				agent,
				tui,
				&state.messages,
				state.verbosity,
				&mut state.shell_notes,
				&mut state.composer,
				&mut active_turn,
				&mut state.queued_prompts,
				&mut state.memory_preamble,
				false,
			)
		})
	} else {
		Ok(())
	};
	restore_session_turn(turns, active_id, active_scope, &mut active_turn);
	result
}

/// A tab's first prompt goes to the model with the notes earlier sessions left that match it.
async fn recall_for_first_prompt(
	input: &str,
	tui: &mut InlineTui,
	sessions: &mut [session::SessionState],
) -> Result<()> {
	let Some(index) = active_session_index(tui, sessions) else {
		return Ok(());
	};
	if !sessions[index].messages.is_empty() {
		return Ok(());
	}
	sessions[index].memory_preamble = commands::first_prompt_notes(input, tui).await?;
	Ok(())
}

fn cancel_active_turn(
	tui: &mut InlineTui,
	sessions: &mut [session::SessionState],
	turns: &mut Vec<SessionTurn<'_>>,
	session_id: SessionId,
) -> Result<bool> {
	let Some((mut session_turn, scope)) = remove_turn_with_own_scope(turns, session_id) else {
		return Ok(false);
	};
	with_session_scope_sync(scope, || {
		tui.set_output_session(session_id);
		if let Some(state) = sessions.iter_mut().find(|state| state.id == session_id) {
			session_turn
				.turn
				.cancel(tui, &mut state.messages, state.verbosity)?;
			state.queued_prompts.clear();
		}
		mark_unread_if_background(tui, session_id);
		Ok(true)
	})
}

fn retry_active_turn(
	tui: &mut InlineTui,
	turns: &mut [SessionTurn<'_>],
	session_id: SessionId,
) {
	tui.set_output_session(session_id);
	if let Some(session_turn) = turns
		.iter_mut()
		.find(|session_turn| session_turn.session_id == session_id)
		&& session_turn.turn.is_sleeping()
	{
		session_turn.turn.resume_after_backoff();
	}
}

fn start_queued_turns<'a>(
	agent: &'a Agent,
	tui: &mut InlineTui,
	sessions: &mut [session::SessionState],
	turns: &mut Vec<SessionTurn<'a>>,
	model_switch_pending: bool,
) -> Result<()> {
	if model_switch_pending {
		return Ok(());
	}
	for state in sessions.iter_mut() {
		let session_id = state.id;
		if turn_index(turns, session_id).is_some() {
			continue;
		}
		if state.queued_prompts.is_empty() && !state.pending_bg_wakeups.is_empty() {
			events::promote_background_wakeups(
				session_id,
				&mut state.pending_bg_wakeups,
				&mut state.queued_prompts,
				&mut state.announced_bg_wakeups,
			);
		}
		let Some(next_prompt) = state.queued_prompts.pop_front() else {
			continue;
		};
		let scope = state.scope.clone();
		tui.set_output_session(session_id);
		context::enforce_context_watermarks(&mut state.messages, tui)?;
		// What the model reads before the prompt and the screen never shows: the notes earlier
		// sessions left for a tab's first prompt, then the `$` runs since the last turn.
		let turn = with_session_scope_sync(scope.clone(), || {
			ActiveTurn::start(
				agent,
				tui,
				next_prompt,
				format!(
					"{}{}",
					state.memory_preamble,
					shell_preamble(&state.shell_notes)
				),
				state.verbosity,
				state.composer.take_attachments(),
				&state.messages,
			)
		})?;
		state.shell_notes.clear();
		state.memory_preamble.clear();
		turns.push(SessionTurn {
			session_id,
			scope,
			turn,
		});
	}
	Ok(())
}

/// Poll every turn without awaiting any one stream to completion. Task-local attribution wraps
/// the actual stream/backoff poll, so rig tools and all nested spawns inherit the owning tab.
async fn poll_session_turns(
	turns: &mut Vec<SessionTurn<'_>>,
) -> (usize, SessionId, TurnPollEvent) {
	let polls: Vec<_> = turns
		.iter_mut()
		.enumerate()
		.map(|(index, session_turn)| {
			let session_id = session_turn.session_id;
			Box::pin(with_session_scope(session_turn.scope.clone(), async move {
				(
					index,
					session_id,
					poll_active_turn(&mut session_turn.turn).await,
				)
			}))
		})
		.collect();
	let (ready, _, _) = select_all(polls).await;
	ready
}

fn handle_turn_poll(
	index: usize,
	event: TurnPollEvent,
	tui: &mut InlineTui,
	sessions: &mut [session::SessionState],
	turns: &mut Vec<SessionTurn<'_>>,
	dirty: &mut bool,
	stream_dirty: &mut bool,
) -> Result<()> {
	let Some(scope) = turns.get(index).map(|turn| turn.scope.clone()) else {
		return Ok(());
	};
	with_session_scope_sync(scope, || {
		handle_turn_poll_scoped(index, event, tui, sessions, turns, dirty, stream_dirty)
	})
}

fn handle_turn_poll_scoped(
	index: usize,
	event: TurnPollEvent,
	tui: &mut InlineTui,
	sessions: &mut [session::SessionState],
	turns: &mut Vec<SessionTurn<'_>>,
	dirty: &mut bool,
	stream_dirty: &mut bool,
) -> Result<()> {
	let Some(session_id) = turns.get(index).map(|session_turn| session_turn.session_id) else {
		return Ok(());
	};
	let Some(session_index) = sessions.iter().position(|state| state.id == session_id) else {
		return Ok(());
	};
	tui.set_output_session(session_id);
	match event {
		TurnPollEvent::BackoffElapsed => {
			turns[index].turn.resume_after_backoff();
			*dirty = true;
		}
		TurnPollEvent::OwnShellDone => {
			let state = &mut sessions[session_index];
			match turns[index].turn.finish_own_shell(tui, state.verbosity)? {
				OwnShellOutcome::Continue => *dirty = true,
				OwnShellOutcome::Done { run, images } => {
					turns.remove(index);
					if !run.is_empty() {
						state.shell_notes.push(run);
						// The last few runs are enough for the model to know about.
						if state.shell_notes.len() > 3 {
							let stale = state.shell_notes.len() - 3;
							state.shell_notes.drain(..stale);
						}
					}
					// Nothing was asked of the model, so the images go back to the draft.
					for image in images {
						state.composer.attach(image);
					}
					*dirty = true;
					*stream_dirty = false;
				}
			}
		}
		TurnPollEvent::StreamStalled => {
			*dirty = true;
			*stream_dirty = false;
			let disposition = turns[index].turn.handle_stream_error(
				"LLM stream stalled with no response bytes received for 90s",
				tui,
				sessions[session_index].verbosity,
			)?;
			if let StreamErrorDisposition::Fatal(formatted) = disposition {
				let session_turn = turns.remove(index);
				session_turn.turn.abort_with_formatted_error(
					tui,
					&mut sessions[session_index].messages,
					&formatted,
				)?;
				mark_unread_if_background(tui, session_id);
			}
		}
		TurnPollEvent::Stream(stream_item) => match stream_item {
			Some(Ok(item)) => {
				let state = &mut sessions[session_index];
				let committed = turns[index].turn.handle_stream_item(
					item,
					tui,
					state.verbosity,
					&mut state.session_cost,
					&mut state.session_tokens,
					&mut state.session_cached_tokens,
				)?;
				if committed {
					*dirty = true;
					*stream_dirty = false;
				} else {
					*stream_dirty = true;
				}
			}
			Some(Err(err)) => {
				*dirty = true;
				*stream_dirty = false;
				let disposition = turns[index].turn.handle_stream_error(
					&err.to_string(),
					tui,
					sessions[session_index].verbosity,
				)?;
				if let StreamErrorDisposition::Fatal(formatted) = disposition {
					let session_turn = turns.remove(index);
					session_turn.turn.abort_with_formatted_error(
						tui,
						&mut sessions[session_index].messages,
						&formatted,
					)?;
					mark_unread_if_background(tui, session_id);
				}
			}
			None => {
				*dirty = true;
				*stream_dirty = false;
				let mut session_turn = turns.remove(index);
				let state = &mut sessions[session_index];
				session_turn
					.turn
					.finish(tui, &mut state.messages, state.verbosity)?;
				verification::maybe_enqueue_verification_gate(
					tui,
					&mut state.queued_prompts,
					&mut state.auto_verify_used,
				)?;
				mark_unread_if_background(tui, session_id);
			}
		},
	}
	Ok(())
}

fn route_subagent_notification(
	notif: crate::loop_v1::tools::delegate::SubagentNotification,
	tui: &mut InlineTui,
	sessions: &mut [session::SessionState],
) -> Result<()> {
	use crate::loop_v1::tools::delegate::SubagentNotification;

	let origin = events::subagent_notification_session(&notif);
	let renders = !matches!(
		&notif,
		SubagentNotification::Progress { .. }
			| SubagentNotification::Queued { .. }
			| SubagentNotification::Started { .. }
	);
	let Some(index) = sessions.iter().position(|state| state.id == origin) else {
		let fallback = sessions
			.iter()
			.position(|state| state.id == session::MAIN_SESSION_ID)
			.unwrap_or(0);
		if let Some(state) = sessions.get(fallback) {
			tui.set_output_session(state.id);
			tui.commit_error(&format!(
				"discarded a late subagent event for closed tab #{origin}"
			))?;
		}
		return Ok(());
	};
	tui.set_output_session(origin);
	let state = &mut sessions[index];
	events::handle_subagent_notification(
		notif,
		tui,
		&mut state.pending_bg_wakeups,
		&mut state.session_cost,
		&mut state.session_tokens,
		&mut state.session_cached_tokens,
	)?;
	if renders {
		mark_unread_if_background(tui, origin);
	}
	Ok(())
}

fn draw_active_session(
	tui: &mut InlineTui,
	sessions: &[session::SessionState],
	turns: &[SessionTurn<'_>],
	workspace_name: &str,
	active_model: &str,
	tool_count: usize,
) -> Result<()> {
	let Some(index) = active_session_index(tui, sessions) else {
		return Ok(());
	};
	let active_id = sessions[index].id;
	let state = &sessions[index];
	with_session_scope_sync(state.scope.clone(), || {
		let queued_vec: Vec<String> = state.queued_prompts.iter().cloned().collect();
		let snapshot = StatusSnapshot {
			workspace: workspace_name,
			model: active_model,
			tool_count,
			message_count: state.messages.len(),
			verbosity: state.verbosity,
			session_cost: state.session_cost,
			max_session_cost_usd: state.scope.budget.snapshot().max_session_cost_usd,
			session_tokens: state.session_tokens,
			session_cached_tokens: state.session_cached_tokens,
			queued_prompts: state.queued_prompts.len(),
			queued_items: &queued_vec,
			// These three counters intentionally remain process-global; the ops drawer labels
			// them "global swarm". Turn, draft, queue, history and spend above are tab-local.
			active_subagents: crate::loop_v1::tools::delegate::active_subagent_count(),
			queued_subagents: crate::loop_v1::tools::delegate::queued_subagent_count(),
			completed_subagents: crate::loop_v1::tools::delegate::completed_subagent_count(),
			unverified_files: workspace_unverified_count(),
			turn: turns
				.iter()
				.find(|session_turn| session_turn.session_id == active_id)
				.map(|session_turn| &session_turn.turn.ui),
		};
		tui.set_output_session(active_id);
		let compaction = prune::GLOBAL_COMPACTION.snapshot();
		tui.set_context(
			&state.messages,
			compaction
				.auto_enabled
				.then_some(compaction.auto_compact_tokens),
		);
		tui.draw(&state.composer, &snapshot)
	})
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use super::{
		LOCAL_SYSTEM_PROMPT, NO_GIT_SECTION, SYSTEM_PROMPT, ScopedTurn, SessionId,
		compose_orchestrator_prompt, remove_turn_with_own_scope, session_prompt_for,
	};
	use crate::loop_v1::{
		budget::{BudgetConfig, SharedBudget},
		dotenv::Env,
		session::{SessionScope, current_session_scope, with_session_scope_sync},
		swarm::{MAYOR_SYSTEM_PROMPT, OrchestratorMode, SwarmConfig},
		tools::native_count,
	};

	fn scope_for(id: SessionId) -> SessionScope {
		SessionScope::interactive(id, Arc::new(SharedBudget::new(BudgetConfig::default())))
	}

	fn inert_turn(id: SessionId, scope: SessionScope) -> ScopedTurn<&'static str> {
		ScopedTurn {
			session_id: id,
			scope,
			turn: "inert",
		}
	}

	#[test]
	fn the_model_on_this_machine_gets_the_short_prompt_and_no_git_gets_a_note() {
		let local = Env::from_toml_str("provider = \"local\"").unwrap();
		assert_eq!(session_prompt_for(&local, true), LOCAL_SYSTEM_PROMPT);
		assert_eq!(session_prompt_for(&local, false), LOCAL_SYSTEM_PROMPT);

		let cloud = Env::from_toml_str("personal = \"sk-ok\"").unwrap();
		let with_git = session_prompt_for(&cloud, true);
		assert!(with_git.contains(SYSTEM_PROMPT));
		assert!(!with_git.contains("No git repository"));
		let without_git = session_prompt_for(&cloud, false);
		assert!(without_git.starts_with(&with_git));
		assert!(without_git.ends_with(NO_GIT_SECTION));
	}

	#[test]
	fn the_card_counts_the_native_tools_a_model_can_call() {
		let names: Vec<String> = ["read_file", "write_file", "mcp__x__y", "grep"]
			.iter()
			.map(|name| name.to_string())
			.collect();
		assert_eq!(native_count(&names), 3);
		assert_eq!(native_count(&[]), 0);
	}

	#[test]
	fn rebuild_prompt_composition_keeps_both_contracts_in_every_mode() {
		// Pure composition: no global config writes, so this cannot race other tests.
		for mode in [OrchestratorMode::Standard, OrchestratorMode::Mayor] {
			let prompt = compose_orchestrator_prompt(&SwarmConfig {
				mode,
				..SwarmConfig::default()
			});
			assert!(
				prompt.contains(SYSTEM_PROMPT),
				"base contract lost in {mode:?}"
			);
			assert!(
				prompt.contains("# Conditional Mayor / Meta-Orchestrator Contract"),
				"conditional contract lost in {mode:?}"
			);
			assert!(
				prompt.contains(MAYOR_SYSTEM_PROMPT),
				"Mayor rules lost in {mode:?}"
			);
			assert!(prompt.contains(&format!("Startup mode: `{}`", mode.as_str())));
		}
	}

	#[test]
	fn cancelling_the_only_turn_uses_its_own_scope_and_leaves_no_turns() {
		let mut turns = vec![inert_turn(7, scope_for(7))];

		let (removed, scope) = remove_turn_with_own_scope(&mut turns, 7).expect("only turn");

		assert_eq!(removed.session_id, 7);
		assert_eq!(scope.interactive_id, Some(7));
		assert!(turns.is_empty(), "the sole running turn must be gone");
		let observed = with_session_scope_sync(scope, || {
			current_session_scope()
				.expect("cancellation scope installed")
				.interactive_id
		});
		assert_eq!(observed, Some(7));
	}

	#[test]
	fn cancelling_the_last_turn_never_indexes_the_successor() {
		let mut turns = vec![
			inert_turn(3, scope_for(3)),
			inert_turn(5, scope_for(5)),
			inert_turn(9, scope_for(9)),
		];

		let (removed, scope) = remove_turn_with_own_scope(&mut turns, 9).expect("last turn");

		assert_eq!(removed.session_id, 9);
		assert_eq!(scope.interactive_id, Some(9));
		assert_eq!(
			turns
				.iter()
				.map(|entry| entry.session_id)
				.collect::<Vec<_>>(),
			vec![3, 5],
			"earlier tabs keep their own running turns"
		);
	}

	#[test]
	fn cancelling_a_middle_turn_does_not_adopt_the_successors_scope() {
		let mut turns = vec![
			inert_turn(3, scope_for(3)),
			inert_turn(5, scope_for(5)),
			inert_turn(9, scope_for(9)),
		];

		let (removed, scope) = remove_turn_with_own_scope(&mut turns, 5).expect("middle turn");

		assert_eq!(removed.session_id, 5);
		assert_eq!(
			scope.interactive_id,
			Some(5),
			"cancelling tab #5 must not inherit successor tab #9's scope"
		);
		let observed = with_session_scope_sync(scope, || {
			current_session_scope()
				.expect("cancellation scope installed")
				.interactive_id
		});
		assert_eq!(observed, Some(5));
		assert_eq!(
			turns
				.iter()
				.map(|entry| entry.session_id)
				.collect::<Vec<_>>(),
			vec![3, 9],
			"surviving turns keep their order"
		);
		assert_eq!(turns[0].scope.interactive_id, Some(3));
		assert_eq!(turns[1].scope.interactive_id, Some(9));
	}

	#[test]
	fn cancelling_an_unknown_turn_leaves_all_tabs_untouched() {
		let mut turns = vec![inert_turn(3, scope_for(3)), inert_turn(9, scope_for(9))];

		assert!(remove_turn_with_own_scope(&mut turns, 42).is_none());
		assert_eq!(
			turns
				.iter()
				.map(|entry| entry.session_id)
				.collect::<Vec<_>>(),
			vec![3, 9]
		);
	}
}
