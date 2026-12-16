//! The event loop: the boot screen, the TUI select loop, and the shutdown path.
//!
//! Submodules:
//! - intro: the cards a session opens with.
//! - setup: everything the loop builds once, before its first iteration.
//! - rebuild: what is rebuilt between turns, while no turn borrows the agent.
//! - term: terminal events, the workbench's keys, and the composer's.
//! - inbox: what the loop does when each message it waits for arrives.
//! - search: the offers of the first run and what its search of Hugging Face shows and records.
//! - tick: everything that happens on the frame clock.
//! - shutdown: the way out, and what the session cost.
//! - state: the mutable state the loop carries from one iteration to the next.

use std::time::Duration;

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::text::Line;
use tokio::{runtime::Runtime, sync::mpsc, time};

use refinery_base::Error;
use refinery_base::{
	ModelSpec, Result,
	dotenv::{Env, Provider},
};
use refinery_catalog::workspace_display_name;
use refinery_mcp::{McpBootEvent, McpServerSpec};
use refinery_models::hub::Hit;
use refinery_models::machine::machine_line;
use refinery_models::models::{self, Model};
use refinery_tui::cards::err;
use refinery_tui::{BootState, FRAME, FirstRun, FirstRunAnswer, FrontEnd, InlineTui};

use super::{
	AgentLoop, build_with_live_prompt,
	dispatch::{CommandDispatch, dispatch_command},
	draw::draw_active_session,
	poll::{handle_turn_poll, poll_session_turns},
	session,
	submit::start_queued_turns,
	turns::SessionTurn,
	workbench_sync::sync_tab_metadata,
};

mod inbox;
mod intro;
mod rebuild;
mod search;
mod setup;
mod shutdown;
mod state;
mod term;
mod tick;

use self::search::{nothing_line, offers_of, record, search_hit};
use self::{term::handle_term_event, tick::on_frame_tick};

/// What is happening with a model being fetched under the splash.
enum ModelEvent {
	/// How far the download has got.
	Far(models::Progress),
	/// The model is here.
	Here(&'static str),
}

/// One search of the Hugging Face Hub in flight, owned by its future: dropping it is how the
/// request is called off, and a second query replaces the first by dropping it.
type Search = refinery_base::BoxedFuture<'static, Result<Vec<Hit>, Error>>;

/// What the wait for the keys and for the search came back with.
enum Step {
	/// The terminal is gone: the first run is left.
	Done,
	/// A key, a paste, or a resize.
	Event(Event),
	/// The search in flight answered.
	Answer(Result<Vec<Hit>, Error>),
}

/// The search that runs for `words`. The Hub is built inside the future, so the future owns
/// everything it touches and is one the loop can drop at will.
fn start_search(words: String) -> Search {
	Box::pin(async move {
		let hub = refinery_models::hub::Hub::new()?;
		hub.search(&words).await
	})
}

/// The screen that asks which models to fetch, or for a key instead, shown until it is answered.
/// While it is up, `s` opens a search of Hugging Face: the words go out from here, one search at
/// a time, and the hits are kept on this side — the screen holds only what it shows of them.
async fn ask_which_models(
	tui: &mut dyn FrontEnd,
	term_rx: &mut mpsc::UnboundedReceiver<Event>,
) -> Result<FirstRunAnswer> {
	let machine = refinery_models::machine::machine();
	let mut ask =
		FirstRun::new(offers_of(models::installed, machine)).on(Some(machine_line(machine)));
	// The hits the screen's results are of, in the order they are shown: a confirmed pick is
	// resolved against these, since the screen holds only the words.
	let mut found: Vec<Hit> = Vec::new();
	// The one search in flight, and the words it went out with; the words tell what an answer
	// came back of, once the future that owns its copy is gone.
	let mut words = String::new();
	let mut search: Option<Search> = None;
	loop {
		tui.draw_first_run(&ask)?;
		// The keys and the search are waited on together, so a slow answer never holds a key
		// back. The step is taken out first: the future in `search` borrows it, and the arms
		// below put things in its place.
		let step = tokio::select! {
			maybe_event = term_rx.recv() => match maybe_event {
				Some(event) => Step::Event(event),
				None => Step::Done,
			},
			outcome = async {
				match search.as_mut() {
					// The one search in flight, polled through its box, so it carries on where
					// a key left off.
					Some(search) => search.as_mut().await,
					// No search is out: the loop waits on the keys alone.
					None => std::future::pending().await,
				}
			} => Step::Answer(outcome),
		};
		match step {
			Step::Done => return Ok(FirstRunAnswer::NotNow),
			Step::Event(event) => match event {
				Event::Resize(_, _) => tui.handle_resize(),
				Event::Paste(pasted) => ask.paste(&pasted),
				Event::Key(key) if key.kind != KeyEventKind::Release => {
					match ask.key(key) {
						Some(FirstRunAnswer::Key(key)) => match save_key(&key) {
							Ok(()) => return Ok(FirstRunAnswer::Key(key)),
							Err(message) => ask.fail(message.to_string()),
						},
						Some(answer) => return Ok(answer),
						None => {}
					}
					// A key may have set a search going or confirmed a pick; a second query
					// replaces the first by dropping it.
					if let Some(asked) = ask.take_query() {
						words = asked.clone();
						found.clear();
						search = Some(start_search(asked));
					}
					if let Some((repo, file)) = ask.take_pick() {
						match record(&found, &repo, &file, machine, models::pick) {
							Ok(offer) => ask.picked(offer),
							Err(message) => ask.fail(message),
						}
					}
				}
				_ => {}
			},
			Step::Answer(outcome) => {
				// The search that answered is out of its place; the next query starts one afresh.
				search = None;
				match outcome {
					// A result is handed over wherever the screen has got to since: backing out
					// of the waiting only hides it, and `s` finds it again.
					Ok(hits) if hits.is_empty() => ask.nothing(nothing_line(&words)),
					Ok(hits) => {
						let shown = hits.iter().map(|hit| search_hit(hit, machine)).collect();
						ask.results(shown);
						found = hits;
					}
					Err(error) => ask.search_failed(error.to_string()),
				}
			}
		}
	}
}

/// Save a key typed on the first run, and say so when the start that follows would not use it.
fn save_key(key: &str) -> std::result::Result<(), Error> {
	let saved = refinery_base::dotenv::save_api_key(key, None, None)?;
	let env = Env::new().map_err(|error| {
		format!(
			"the key is saved in {}, but the configuration did not read back: {error}",
			saved.path.display()
		)
	})?;
	if env.provider == Provider::Local {
		return Err(format!(
			"the key is saved in {}, but {} still asks for the model on this machine, so it \
			 would not be used",
			saved.path.display(),
			env.source
		)
		.into());
	}
	Ok(())
}

/// What the card and the status line call the model that answers. A hosted model is named by its
/// spec. The one on this machine is named by the model that answers, for its spec has one name,
/// the catalogue's first chat model, whatever the engine was given: a model picked from the Hub,
/// or one chosen with `/models use`, serves under that spec just the same.
fn model_label(spec: &ModelSpec) -> &str {
	match spec {
		ModelSpec::Local => models::answering().title,
		_ => spec.as_str(),
	}
}

impl AgentLoop {
	/// Launch the Tokio runtime, ask on the first run which models to fetch, animate the live
	/// subsystem boot screen, and run the interactive TUI.
	pub fn run() -> Result<()> {
		Self::run_with(Vec::new())
	}

	/// The same, with slash commands the session pre-runs once the UI is up: what
	/// `refinery <state>` opens in. They run in the main tab, in order, and whatever they start
	/// is polled like any other turn.
	pub fn run_with(init: Vec<String>) -> Result<()> {
		Self::run_with_front_end(init, || {
			InlineTui::new().map(|tui| Box::new(tui) as Box<dyn FrontEnd>)
		})
	}

	/// The loop with a front-end of the caller's making: the same boot, first run, splash and
	/// session as [`Self::run_with`], said to the front-end through the trait. `make` runs on
	/// the loop thread, at the point where the terminal would be entered and after the
	/// configuration is read, so the front-end need not be `Send`; what entering and leaving
	/// its own hardware takes — raw mode, the panic hook, the restore — stays with its type.
	pub fn run_with_front_end(
		init: Vec<String>,
		make: impl FnOnce() -> Result<Box<dyn FrontEnd>>,
	) -> Result<()> {
		let rt = Runtime::new()?;
		rt.block_on(async {
			// Validate the configuration before entering the front-end so config errors exit
			// cleanly. It is read again when a key is pasted on the first run, so that start
			// uses it.
			let mut env = Env::new()?;
			// A game's default cap and its white cell read what this run booted with.
			refinery_legacy_matrix_wargame::tabs::install_env(env.clone());
			// Which models are on this machine, read once: the tools the model is offered follow it.
			models::refresh();
			let mut front_end = make()?;
			let mut term_rx = front_end.spawn_event_reader();

			// The session answers through the model on this machine, and no chat model is here or
			// chosen to be: ask which models to fetch, and keep the answer.
			let chosen = models::choice();
			if env.provider == Provider::Local
				&& !models::chats().any(models::installed)
				&& !models::chats().any(|model| chosen.wants(model))
			{
				match ask_which_models(front_end.as_mut(), &mut term_rx).await? {
					FirstRunAnswer::Fetch(ids) => {
						for model in models::all()
							.iter()
							.filter(|model| ids.contains(&model.id.to_string()))
						{
							models::want(model, true)?;
						}
						// The chat model that was ticked is the one that answers.
						if let Some(chat) =
							models::chats().find(|model| ids.iter().any(|id| id == model.id))
						{
							models::answer_with(chat)?;
						}
					}
					FirstRunAnswer::Key(_) => {
						// The key is in the file now, so what this run answers through is read
						// again: nothing is fetched, and the session is built on the key.
						env = Env::new()?;
						refinery_legacy_matrix_wargame::tabs::install_env(env.clone());
					}
					FirstRunAnswer::NotNow => {
						// The screen is let go first, so this is said to a terminal in its own state.
						drop(term_rx);
						drop(front_end);
						println!(
							"No model was chosen, so there is nothing here to answer with.\n\
							 Run `refinery setup` to paste an API key or fetch a model, and \
							 `refinery doctor` to see what this machine is set up for.\n\n{}",
							refinery_base::dotenv::key_lookup_message()
						);
						return Ok(());
					}
				}
			}
			// A model chosen and not here yet is fetched without asking.
			let choice = models::choice();
			let wanted: Vec<&'static Model> = models::all()
				.iter()
				.filter(|model| choice.wants(model))
				.collect();

			let workspace_name = workspace_display_name();
			// The hold is installed before the splash is drawn, so the servers it lists are the
			// ones that may start: a server of the workspace's own configuration waits for the
			// user's ok, and the opening cards ask for it once the session is up.
			refinery_mcp::hold::install(env.effective_mcp_servers());
			let starting: Vec<McpServerSpec> = env
				.effective_mcp_servers()
				.iter()
				.filter(|spec| !refinery_mcp::hold::needs_approval(spec))
				.cloned()
				.collect();
			let mut boot_state = BootState::new(
				env.model.to_string(),
				env.provider_line(),
				workspace_name.clone(),
				if env.mcp.lazy { &[] } else { &starting },
			);
			let (mcp_tx, mut mcp_rx) = mpsc::unbounded_channel();
			let (model_tx, mut model_rx) = mpsc::unbounded_channel();

			let boot_start = std::time::Instant::now();
			let mut boot_tick = time::interval(FRAME);
			boot_tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);

			let init_fut = Self::fetching_then_built(env, wanted, model_tx, mcp_tx);
			tokio::pin!(init_fut);
			let mut initialized: Option<Self> = None;

			while !boot_state.is_complete() {
				front_end.draw_boot(&boot_state, boot_start.elapsed())?;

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
							Event::Resize(_, _) => front_end.handle_resize(),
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
						front_end.step_tick();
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
				.run_tui(front_end.as_mut(), term_rx, &workspace_name, ready_in, init)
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
			refinery_image::vision::stop().await;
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
		tui: &mut dyn FrontEnd,
		mut term_rx: mpsc::UnboundedReceiver<Event>,
		workspace_name: &str,
		boot_elapsed: Duration,
		init: Vec<String>,
	) -> Result<()> {
		// The bell is read once, before anything is written to the terminal: the configuration is
		// not re-read while the session runs.
		tui.set_bell_enabled(self.env.tui.bell);
		let setup::Setup {
			swarm_session,
			mut sessions,
			mut state,
			mut frame_timer,
			mut subagent_events,
			mut approval_rx,
			mut swarm_job_rx,
			mut watch_tick,
			mut watch_first_tick,
			watch_tx,
			mut watch_rx,
			mut game_rx,
		} = setup::build(&mut self, &mut *tui, workspace_name, boot_elapsed)?;
		let mut init: std::collections::VecDeque<String> = init.into();

		'session: loop {
			self.apply_pending_rebuilds(&mut *tui, &mut state).await?;

			let mut active_turns: Vec<SessionTurn<'_>> = Vec::new();

			// The state this run opened in. Its commands run once, in the main tab, and what
			// they start is polled like any other turn. A command that asks for a model or an
			// MCP change stops the list here: the change is applied first, and the commands
			// after it run under the new one.
			while let Some(command) = init.pop_front() {
				if state.pending_model_switch.is_some() || state.pending_mcp.is_some() {
					init.push_front(command);
					break;
				}
				if dispatch_command(CommandDispatch {
					raw: &command,
					agent: &self.agent,
					tui: &mut *tui,
					sessions: &mut sessions,
					turns: &mut active_turns,
					current_model: &self.active_model,
					provider: self.env.provider,
					tool_names: &state.tool_names,
					mcp_connected: &self.registry.mcp_connected,
					mcp_stopped: &self.registry.mcp_stopped(),
					pending_model_switch: &mut state.pending_model_switch,
					pending_mcp: &mut state.pending_mcp,
					pending_secret: &mut state.pending_secret,
				})
				.await?
					== session::SessionAction::Quit
				{
					break 'session;
				}
				state.dirty = true;
			}

			loop {
				// A model is global. Stop starting work under the old model and wait for every
				// tab, not merely the visible one, before rebuilding the agent.
				if (state.pending_model_switch.is_some()
					|| state.pending_mcp.is_some()
					|| refinery_skills::rebuild_requested())
					&& active_turns.is_empty()
				{
					break;
				}

				start_queued_turns(
					&self.agent,
					&mut *tui,
					&mut sessions,
					&mut active_turns,
					state.pending_model_switch.is_some() || state.pending_mcp.is_some(),
				)?;
				sync_tab_metadata(&mut *tui, &sessions, &active_turns);

				// Memory stopped recording during a turn. It says so once, when it happens.
				if let Some(reason) = refinery_memory::take_notice() {
					tui.commit_system_note("memory", vec![Line::from(err(reason))])?;
					state.dirty = true;
				}

				if state.dirty {
					// A key being typed has the whole viewport: the session is behind it, and
					// nothing typed may be drawn into the transcript.
					if let Some(prompt) = &state.pending_secret {
						tui.draw_secret(prompt)?;
					} else {
						draw_active_session(
							&mut *tui,
							&sessions,
							&active_turns,
							workspace_name,
							model_label(&self.active_model),
							state.tool_names.len(),
						)?;
					}
					state.dirty = false;
				}

				tokio::select! {
					biased;
					maybe_sub = subagent_events.recv(), if state.subagent_stream_open => {
						inbox::subagent(maybe_sub, &mut *tui, &mut sessions, &mut state)?;
					}

					maybe_approval = approval_rx.recv(), if state.approvals_open => {
						inbox::approval(maybe_approval, &mut *tui, &mut state);
					}

					Some(job) = swarm_job_rx.recv() => {
						inbox::swarm_job(job, swarm_session, &mut *tui, &mut sessions, &mut state)?;
					}

					_ = async {
						match watch_tick.as_mut() {
							Some(tick) => tick.tick().await,
							// Guarded by `if watch_tick.is_some()`, so this never resolves.
							None => std::future::pending().await,
						}
					}, if watch_tick.is_some() => {
						inbox::watch_tick(&mut watch_first_tick, &watch_tx);
					}

					Some(card) = watch_rx.recv() => {
						inbox::watch_card(card, &mut *tui)?;
						state.dirty = true;
					}

					Some(notice) = game_rx.recv() => {
						inbox::game_notice(&mut *tui, notice)?;
						state.dirty = true;
					}

					maybe_ev = term_rx.recv() => {
						let Some(ev) = maybe_ev else {
							break 'session;
						};
						if handle_term_event(
							&self,
							ev,
							&mut *tui,
							&mut sessions,
							&mut active_turns,
							&mut state,
						)
						.await?
						{
							break 'session;
						}
					}

					(turn_index, _, turn_ev) = poll_session_turns(&mut active_turns), if !active_turns.is_empty() => {
						handle_turn_poll(
							turn_index,
							turn_ev,
							&mut *tui,
							&mut sessions,
							&mut active_turns,
							&mut state.dirty,
							&mut state.stream_dirty,
						)?;
					}

					_ = frame_timer.tick() => {
						on_frame_tick(&mut *tui, &mut sessions, &mut active_turns, &mut state)?;
					}
				}
			}
		}

		self.finish_session(&mut *tui, &sessions).await
	}
}
#[cfg(test)]
mod tests;
