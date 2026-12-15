//! Everything the interactive loop builds once, before its first iteration.

use std::time::Duration;

use tokio::{
	sync::{broadcast, mpsc},
	time,
};

use crate::{session, swarm_commands};
use refinery_base::Result;
use refinery_legacy_matrix_wargame::tabs::{TabNotice, subscribe as subscribe_game_notices};
use refinery_swarm::delegate::{SubagentNotification, subscribe_subagent_events};
use refinery_tools::approval::{ApprovalEvent, set_approval_listener, subscribe_approvals};
use refinery_tui::{FRAME, FrontEnd};

use super::super::AgentLoop;
use super::state::LoopState;

/// The wiring the `'session` loop holds for as long as it runs.
pub(super) struct Setup {
	/// The token stamped onto every swarm job spawned while this sink is installed.
	pub(super) swarm_session: u64,
	/// Persistent, lifetime-free tab state, which survives every model rebuild.
	pub(super) sessions: Vec<session::SessionState>,
	pub(super) state: LoopState,
	pub(super) frame_timer: time::Interval,
	pub(super) subagent_events: broadcast::Receiver<SubagentNotification>,
	pub(super) approval_rx: broadcast::Receiver<ApprovalEvent>,
	pub(super) swarm_job_rx: mpsc::UnboundedReceiver<swarm_commands::SwarmJobMessage>,
	/// The watch clock, which exists only when a watch interval is configured.
	pub(super) watch_tick: Option<time::Interval>,
	/// Whether the watch clock's immediate first tick has been spent arming it.
	pub(super) watch_first_tick: bool,
	pub(super) watch_tx: mpsc::UnboundedSender<String>,
	pub(super) watch_rx: mpsc::UnboundedReceiver<String>,
	/// The games the tabs play, one notice at a time, whatever tab they run in.
	pub(super) game_rx: mpsc::UnboundedReceiver<TabNotice>,
}

/// Commit the cards the session opens with, then open every channel, timer and state the loop
/// needs.
pub(super) fn build(
	agent: &mut AgentLoop,
	tui: &mut dyn FrontEnd,
	workspace_name: &str,
	boot_elapsed: Duration,
) -> Result<Setup> {
	let mut tool_names = agent.registry.active_tool_names(&agent.active_model);
	tool_names.sort();
	agent.commit_opening_cards(tui, workspace_name, boot_elapsed, &tool_names)?;

	let (swarm_job_tx, swarm_job_rx) =
		mpsc::unbounded_channel::<swarm_commands::SwarmJobMessage>();
	let swarm_session = swarm_commands::set_job_sink(swarm_job_tx);

	// Persistent, lifetime-free tab state survives every model rebuild. Turns borrowing
	// `agent.agent` are created in a narrower scope inside the outer model loop.
	let sessions = vec![session::SessionState::new(
		session::MAIN_SESSION_ID,
		"main",
		agent.env.verbosity,
	)];
	tui.ensure_output_session(session::MAIN_SESSION_ID);
	tui.set_output_session(session::MAIN_SESSION_ID);

	// Tool calls ask the user before they run. The TUI is the only one that may answer.
	let approval_rx = subscribe_approvals();
	set_approval_listener(true);
	let state = LoopState::new(tool_names);

	let mut frame_timer = time::interval(FRAME);
	frame_timer.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
	let subagent_events = subscribe_subagent_events();

	// The watches that are due run on their own tick, in a task, and land as a card. `0`
	// turns the tick off, so the interval exists only when one is wanted; the first tick of
	// an interval is immediate, and the first look waits the interval out instead.
	let watch_tick = (agent.env.watch.interval_minutes > 0).then(|| {
		let mut tick = time::interval(Duration::from_secs(
			u64::from(agent.env.watch.interval_minutes) * 60,
		));
		tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
		tick
	});
	let watch_first_tick = watch_tick.is_some();
	let (watch_tx, watch_rx) = mpsc::unbounded_channel::<String>();
	let game_rx = subscribe_game_notices();

	Ok(Setup {
		swarm_session,
		sessions,
		state,
		frame_timer,
		subagent_events,
		approval_rx,
		swarm_job_rx,
		watch_tick,
		watch_first_tick,
		watch_tx,
		watch_rx,
		game_rx,
	})
}
