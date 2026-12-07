//! The event loop: the boot screen, the TUI select loop, and the shutdown path.

use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};
use tokio::{runtime::Runtime, sync::mpsc, time};

use crate::{
	Result,
	loop_v1::{
		catalog::{native_count, workspace_display_name},
		dotenv::{Env, Provider},
		local::LocalServer,
		mcp::McpBootEvent,
		model::ModelSpec,
		models::{self, Kind, Model},
		session::with_session_scope_sync,
		swarm::persistence,
		swarm::worktree::workspace_is_git_repo,
		tools::workspace::workspace_root,
		tui::{
			BootState, ComposerAction, FirstRun, FirstRunAnswer, InlineTui, KeyRoute, Offer,
			theme::{ACCENT_ERR, BRAND_CYAN, TEXT_BODY, TEXT_DIM, TEXT_MUTED},
		},
	},
};

use super::{
	AgentLoop, build_with_live_prompt,
	completion_feed::CompletionFeed,
	dispatch::dispatch_command,
	draw::draw_active_session,
	events,
	notify::route_subagent_notification,
	poll::{handle_turn_poll, poll_session_turns},
	session,
	submit::{
		cancel_active_turn, recall_for_first_prompt, retry_active_turn, start_queued_turns,
		submit_prompt,
	},
	swarm_commands,
	turns::{SessionTurn, active_session_index},
	workbench_sync::{mark_unread_if_background, sync_tab_metadata},
};

/// What is happening with a model being fetched under the splash.
enum ModelEvent {
	/// How far the download has got.
	Far(models::Progress),
	/// The model is here.
	Here(&'static str),
}

/// The models offered on the first run: those not on this machine, in the catalog's order.
fn offers_of(here: impl Fn(&'static Model) -> bool) -> Vec<Offer> {
	models::MODELS
		.iter()
		.filter(|model| !here(model))
		.map(|model| Offer {
			id: model.id.to_string(),
			title: model.title.to_string(),
			bytes: model.bytes(),
			blurb: model.blurb.to_string(),
			required: model.kind == Kind::Chat,
			ticked: matches!(model.kind, Kind::Chat | Kind::Vision),
		})
		.collect()
}

/// The screen that asks which models to fetch, shown until it is answered.
async fn ask_which_models(
	tui: &mut InlineTui,
	term_rx: &mut mpsc::UnboundedReceiver<Event>,
) -> Result<FirstRunAnswer> {
	let mut ask = FirstRun::new(offers_of(models::installed));
	loop {
		tui.draw_first_run(&ask)?;
		let Some(event) = term_rx.recv().await else {
			return Ok(FirstRunAnswer::NotNow);
		};
		match event {
			Event::Resize(_, _) => tui.handle_resize(),
			Event::Key(key) if key.kind != KeyEventKind::Release => {
				if let Some(answer) = ask.key(key) {
					return Ok(answer);
				}
			}
			_ => {}
		}
	}
}

impl AgentLoop {
	/// Launch the Tokio runtime, ask on the first run which models to fetch, animate the live
	/// subsystem boot screen, and run the interactive TUI.
	pub fn run() -> Result<()> {
		let rt = Runtime::new()?;
		rt.block_on(async {
			// Validate the configuration before entering raw mode so config errors exit cleanly.
			let env = Env::new()?;
			// A game's default cap and its white cell read what this run booted with.
			crate::loop_v1::wargame::tabs::install_env(env.clone());
			// Which models are on this machine, read once: the tools the model is offered follow it.
			models::refresh();
			let mut tui = InlineTui::new()?;
			let mut term_rx = tui.spawn_event_reader();

			// The session answers through the model on this machine, and that model is neither
			// here nor chosen to be: ask which models to fetch, and keep the answer.
			let chat = models::by(Kind::Chat);
			if env.provider == Provider::Local
				&& !models::installed(chat)
				&& !models::choice().wants(chat)
			{
				match ask_which_models(&mut tui, &mut term_rx).await? {
					FirstRunAnswer::Fetch(ids) => {
						for model in models::MODELS
							.iter()
							.filter(|model| ids.contains(&model.id.to_string()))
						{
							models::want(model, true)?;
						}
					}
					FirstRunAnswer::NotNow => {
						// The screen is let go first, so this is said to a terminal in its own state.
						drop(term_rx);
						drop(tui);
						println!(
							"No model was chosen, so there is nothing here to answer with. Start refinery \
							 again to fetch one, or add an API key.\n{}",
							crate::loop_v1::dotenv::key_lookup_message()
						);
						return Ok(());
					}
				}
			}
			// A model chosen and not here yet is fetched without asking.
			let choice = models::choice();
			let wanted: Vec<&'static Model> = models::MODELS
				.iter()
				.filter(|model| choice.wants(model))
				.collect();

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
			let (model_tx, mut model_rx) = mpsc::unbounded_channel();

			let boot_start = std::time::Instant::now();
			let mut boot_tick = time::interval(Duration::from_millis(33));
			boot_tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);

			let init_fut = Self::fetching_then_built(env, wanted, model_tx, mcp_tx);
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
					Some(model_ev) = model_rx.recv() => {
						match model_ev {
							ModelEvent::Far(far) => boot_state.fetching(
								far.model.id,
								far.file.at,
								far.done,
								far.total,
							),
							ModelEvent::Here(id) => boot_state.fetched(id),
						}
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

	/// Whether a vision model came to this machine or left it since the agent was built, and, if
	/// so, the agent built again with the tools that follow: a picture is read only where there is
	/// a vision model to read it, and a server that was started for one is stopped.
	async fn models_moved(&mut self, seeing: &mut bool) -> bool {
		let now = models::vision_here();
		if now == *seeing {
			return false;
		}
		if !now {
			crate::loop_v1::vision::stop().await;
		}
		*seeing = now;
		self.agent = build_with_live_prompt(&self.env, &self.active_model, &self.registry);
		true
	}

	/// Each model of `wanted` that is not here fetched, with how far it has got sent to `fetches`,
	/// and then the loop built.
	async fn fetching_then_built(
		env: Env,
		wanted: Vec<&'static Model>,
		fetches: mpsc::UnboundedSender<ModelEvent>,
		mcp_tx: mpsc::UnboundedSender<McpBootEvent>,
	) -> Result<Self> {
		for model in wanted {
			if models::installed(model) {
				continue;
			}
			models::install(model, |progress| {
				let _ = fetches.send(ModelEvent::Far(progress));
			})
			.await?;
			let _ = fetches.send(ModelEvent::Here(model.id));
		}
		Self::from_env(env, Some(mcp_tx)).await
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
			let tools = if native_active == 1 {
				"one tool".to_string()
			} else {
				format!("{native_active} tools")
			};
			// A sentence a line, each within the 76 columns an 80-column screen leaves: a line
			// that wraps is cut in two by the mascot, which sits where the live area begins.
			let mut lines = vec![
				Line::from(format!(
					"Liquid LFM2.5-1.2B-Instruct on mistral.rs, {server}"
				)),
				Line::from(format!("{tools} · a prompt takes a few seconds")),
			];
			if models::vision_here() {
				lines.push(Line::from(
					"LFM2.5-VL-450M, beside it, reads a picture of the workspace for it",
				));
			} else {
				lines.push(Line::from(
					"it reads no pictures: /models install lfm2.5-vl-450m adds a vision model",
				));
				lines.push(Line::from("beside it (902 MB, once)"));
			}
			tui.commit_system_note("local model", lines)?;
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
		// Whether the agent was built with a vision model beside it, as it was built.
		let mut seeing = models::vision_here();
		let mut dirty = true;
		let mut stream_dirty = false;
		let mut completion = CompletionFeed::default();

		let mut frame_timer = time::interval(Duration::from_millis(33));
		frame_timer.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
		let mut subagent_events = crate::loop_v1::swarm::delegate::subscribe_subagent_events();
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
		// The games the tabs play arrive here, one notice at a time, whatever tab they run in.
		let mut game_rx = crate::loop_v1::wargame::tabs::subscribe();

		'session: loop {
			// A model may have been put on this machine by a job, or taken off by a command: what
			// the model is offered follows, and the agent is built again where that changed.
			if self.models_moved(&mut seeing).await {
				tool_names = self.registry.active_tool_names(&self.active_model);
				tool_names.sort();
				dirty = true;
			}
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

					Some(notice) = game_rx.recv() => {
						// A tab's game says something: its table, its ask for a ruling, or the
						// white cell standing down. It draws in the tab that plays it.
						super::commands::game::render_notice(&mut tui, notice)?;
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
								if tui.workbench().picker().open {
									// The picker takes no text: a paste lands nowhere rather than in the
									// composer behind it.
								} else if tui.workbench().palette().open {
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
												} else if crate::loop_v1::wargame::tabs::hint_for(active_id).is_some() {
													// The tab's game waits on its table, so the
													// line is a ruling and not a prompt: it goes
													// to the game, and nothing reaches the model.
													let handed = crate::loop_v1::wargame::tabs::with_game(active_id, |game| game.handle.clone());
													match handed
														.map(|handle| handle.submit_rulings(&input))
													{
														Some(Ok(_)) => {}
														Some(Err(sentence)) => {
															// The parser's own sentence: the game
															// keeps waiting, and says so on its hint.
															tui.commit_error(&sentence)?;
														}
														None => {
															tui.commit_error(
																"no game waits in this tab: send the prompt again",
															)?;
														}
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
									crate::loop_v1::swarm::delegate::active_subagent_count(),
									crate::loop_v1::swarm::delegate::queued_subagent_count(),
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
							// Nothing is streaming: the refinery still moves.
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
			crate::loop_v1::swarm::delegate::shutdown_subagents(Duration::from_secs(2)).await;
		let _ = self.registry.shutdown().await;
		// The vision model's server, if this session started one.
		crate::loop_v1::vision::stop().await;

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

#[cfg(test)]
mod tests {
	use super::*;

	fn ids(offers: &[Offer]) -> Vec<&str> {
		offers.iter().map(|offer| offer.id.as_str()).collect()
	}

	#[test]
	fn the_first_run_offers_what_is_not_here_and_only_the_chat_model_is_needed() {
		let offers = offers_of(|_| false);
		assert_eq!(
			ids(&offers),
			["lfm2.5-1.2b-instruct", "lfm2.5-vl-450m", "sd-turbo"]
		);
		assert_eq!(
			offers
				.iter()
				.map(|offer| offer.required)
				.collect::<Vec<_>>(),
			[true, false, false]
		);
		// The two that answer and read pictures start ticked; drawing waits to be asked for.
		assert_eq!(
			offers.iter().map(|offer| offer.ticked).collect::<Vec<_>>(),
			[true, true, false]
		);
		assert_eq!(offers[1].bytes, 902_225_610);
		assert_eq!(offers[2].blurb, "draws pictures");
		// What is here already is not offered again.
		assert_eq!(
			ids(&offers_of(|model| model.kind == Kind::Chat)),
			["lfm2.5-vl-450m", "sd-turbo"]
		);
		assert!(offers_of(|_| true).is_empty());
	}
}
