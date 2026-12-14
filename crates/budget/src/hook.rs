//! `rig` lifecycle hook enforcing live turn, token, and USD spend budgets.

use std::sync::Arc;

use rig::{
	agent::{
		AgentHook, CompletionCallAction, CompletionCallEvent, DispatchAction, DispatchEvent,
		HookContext, ModelTurnAction, ModelTurnFinished, OutcomeAction, OutcomeEvent,
		RequestPatch, StepEventKind,
	},
	completion::Message,
	effect::EffectKind,
};
use tokio::sync::mpsc;

use refinery_toolpack::root_allowed_tool_names_for_model;

use refinery_base::llm_retry::GLOBAL_RATE_PACER;
use refinery_base::{ModelSpec, TurnUsageSummary};
use refinery_base::{
	OrchestratorMode, swarm_config_snapshot,
	witness::{WitnessState, WitnessVerdict},
};
use refinery_compaction::{
	GLOBAL_COMPACTION, PruneOptions, prune_messages_in_place_with_options,
};

use super::{
	accounting::{estimate_arc_history_tokens, step_usage, unpriced},
	config::SharedBudget,
	limits::{BudgetStepEvent, SubagentRunLimits},
	notify,
};

/// Per-run scratchpad state accumulated across a hooked run.
#[derive(Debug, Clone, Default)]
pub(crate) struct RunScratchState {
	pub(crate) tokens_used: u64,
	pub(crate) cost_usd: f64,
	pub(crate) synthesis_dispatched: bool,
	pub(crate) exhausted_reason: Option<String>,
	pub(crate) pending_tail_notice: Option<String>,
	/// The pending tail notice already says the goal, so neither another nudge nor the
	/// periodic restatement says it again before this notice reaches the model.
	pub(crate) goal_in_pending_notice: bool,
	/// Whether this run has already been told it passed ninety percent of its dollar cap: said
	/// once, for the task's cap.
	pub(crate) task_cost_warned: bool,
	/// Whether this run has already been told it passed ninety percent of the session's cap.
	pub(crate) session_cost_warned: bool,
	/// Whether this run has already said that its hosted calls report no price: said once.
	pub(crate) unpriced_warned: bool,
	pub(crate) witness: WitnessState,
}

/// Whether this turn is the one that says a hosted call priced nothing: the run's first, on
/// a hosted model. The flag it leaves behind keeps the saying to once per run, and a model
/// on this machine never says anything, because nobody charges for it.
pub(crate) fn warn_unpriced_once(
	state: &mut RunScratchState,
	model: &ModelSpec,
	turn_unpriced: bool,
) -> bool {
	if !turn_unpriced || !model.is_hosted() || state.unpriced_warned {
		return false;
	}
	state.unpriced_warned = true;
	true
}

enum HookScope {
	Orchestrator {
		model: ModelSpec,
	},
	Subagent {
		limits: SubagentRunLimits,
		/// The model this worker's calls go to: a hosted one that prices nothing is warned
		/// about, the one on this machine is not.
		model: ModelSpec,
		steer_rx: Option<Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<String>>>>,
		on_event: Option<Arc<dyn Fn(BudgetStepEvent) + Send + Sync>>,
		active_tools: Option<Vec<String>>,
		/// The goal the task was given, for a nudge's closing line and the periodic restatement.
		goal: Option<String>,
		/// The convoy board's between-turn reader for this worker, built by the runner when the
		/// task belongs to a convoy. It returns the capped, fenced block of notes to deliver.
		board_notes: Option<Arc<dyn Fn(usize) -> String + Send + Sync>>,
	},
}

/// `rig` lifecycle hook enforcing dynamic turn, token, and USD spend budgets with
/// cache-preserving final synthesis and mid-flight subagent steering.
enum BudgetBinding {
	/// Fixed ledger used by focused tests and explicitly scoped subagents.
	Fixed(Arc<SharedBudget>),
	/// Resolve the orchestrator's ledger at each hook boundary from its interactive session.
	ActiveSession,
}

pub struct BudgetEnforcementHook {
	binding: BudgetBinding,
	scope: HookScope,
}

impl BudgetEnforcementHook {
	/// Build an orchestrator hook with a fixed ledger, as a test does without a session.
	#[cfg(test)]
	pub(crate) fn orchestrator(shared: Arc<SharedBudget>) -> Self {
		Self {
			binding: BudgetBinding::Fixed(shared),
			scope: HookScope::Orchestrator {
				model: ModelSpec::default(),
			},
		}
	}

	/// Build the shared interactive agent's hook without capturing one tab's ledger.
	#[cfg(test)]
	pub fn orchestrator_active_session() -> Self {
		Self::orchestrator_active_session_for_model(ModelSpec::default())
	}

	/// Build the shared interactive agent's hook with its model-specific schema ceiling.
	pub fn orchestrator_active_session_for_model(model: ModelSpec) -> Self {
		Self {
			binding: BudgetBinding::ActiveSession,
			scope: HookScope::Orchestrator { model },
		}
	}

	fn shared(&self) -> Arc<SharedBudget> {
		match &self.binding {
			BudgetBinding::Fixed(shared) => Arc::clone(shared),
			BudgetBinding::ActiveSession => super::active_budget(),
		}
	}

	/// Build a subagent hook with explicit per-task limits, optional live steering channel,
	/// step telemetry callback, and the model its calls go to.
	pub fn subagent(
		shared: Arc<SharedBudget>,
		limits: SubagentRunLimits,
		steer_rx: Option<Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<String>>>>,
		on_event: Option<Arc<dyn Fn(BudgetStepEvent) + Send + Sync>>,
		model: ModelSpec,
	) -> Self {
		Self {
			binding: BudgetBinding::Fixed(shared),
			scope: HookScope::Subagent {
				limits,
				model,
				steer_rx,
				on_event,
				active_tools: None,
				goal: None,
				board_notes: None,
			},
		}
	}
	/// Narrow the subagent hook to an explicit active tools list per turn.
	pub fn with_active_tools(mut self, active_tools: Vec<String>) -> Self {
		if let HookScope::Subagent {
			active_tools: slot, ..
		} = &mut self.scope
		{
			*slot = Some(active_tools);
		}
		self
	}
	/// Carry the goal the task was given, so a witness nudge and the periodic restatement can
	/// say it again between turns. A blank goal is carried as none.
	pub fn with_goal(mut self, goal: Option<String>) -> Self {
		if let HookScope::Subagent { goal: slot, .. } = &mut self.scope {
			*slot = goal.filter(|text| !text.trim().is_empty());
		}
		self
	}

	/// Carry the convoy board's between-turn reader: called with the worker's turn after the
	/// lead's steering has been appended, it returns the capped, attempt-fenced block of board
	/// notes to deliver, or an empty string when there is none.
	pub fn with_board_notes(
		mut self,
		notes: Arc<dyn Fn(usize) -> String + Send + Sync>,
	) -> Self {
		if let HookScope::Subagent {
			board_notes: slot, ..
		} = &mut self.scope
		{
			*slot = Some(notes);
		}
		self
	}

	/// The goal this worker was given, when the hook was built for one.
	fn task_goal(&self) -> Option<&str> {
		match &self.scope {
			HookScope::Subagent { goal, .. } => goal.as_deref(),
			HookScope::Orchestrator { .. } => None,
		}
	}

	/// Observe one tool outcome with the witness, appending its nudge to the pending tail
	/// notice closed with the goal a worker is serving when one was carried.
	fn observe_witness_outcome(
		&self,
		state: &mut RunScratchState,
		tool_name: &str,
		raw_args: &str,
		is_error: bool,
	) -> WitnessVerdict {
		let v = state
			.witness
			.observe_tool_outcome(tool_name, raw_args, is_error);
		if let WitnessVerdict::Nudge(ref msg) = v {
			append_nudge(state, msg, self.task_goal());
		}
		// A verdict that speaks goes to the run's telemetry too, so the lead's status read can
		// show what the witness last said.
		if !matches!(v, WitnessVerdict::Healthy) {
			let verdict = match &v {
				WitnessVerdict::Nudge(msg) => format!("nudge: {msg}"),
				WitnessVerdict::Abort(reason) => format!("abort: {reason}"),
				WitnessVerdict::Healthy => String::new(),
			};
			self.emit_event(BudgetStepEvent::Witness { verdict });
		}
		v
	}

	pub(crate) fn effective_limits(
		&self,
	) -> (usize, Option<u64>, Option<f64>, Option<f64>, bool) {
		let cfg = self.shared().snapshot();
		match &self.scope {
			HookScope::Orchestrator { .. } => (
				cfg.max_turns,
				cfg.max_turn_tokens,
				cfg.max_turn_cost_usd,
				cfg.max_session_cost_usd,
				cfg.soft_landing,
			),
			HookScope::Subagent { limits, .. } => (
				limits.max_turns,
				limits.max_tokens.or(cfg.max_turn_tokens),
				limits.max_cost_usd.or(cfg.max_turn_cost_usd),
				cfg.max_session_cost_usd,
				cfg.soft_landing,
			),
		}
	}

	async fn drain_steering_directives(&self) -> Vec<String> {
		let HookScope::Subagent {
			steer_rx: Some(rx), ..
		} = &self.scope
		else {
			return Vec::new();
		};
		let mut guard = rx.lock().await;
		let mut notes = Vec::new();
		while let Ok(msg) = guard.try_recv() {
			let trimmed = msg.trim();
			if !trimmed.is_empty() {
				notes.push(trimmed.to_string());
			}
		}
		notes
	}

	/// The convoy board's notes for this worker between turns, already capped and fenced by
	/// the board; empty when this hook carries no board.
	fn drain_board_notes(&self, turn: usize) -> String {
		match &self.scope {
			HookScope::Subagent {
				board_notes: Some(notes),
				..
			} => notes(turn),
			_ => String::new(),
		}
	}

	fn emit_event(&self, ev: BudgetStepEvent) {
		if let HookScope::Subagent {
			on_event: Some(cb), ..
		} = &self.scope
		{
			cb(ev);
		}
	}
}

/// Append the between-turn deliveries in the order they govern: the lead's steering first,
/// then the convoy board's notes, which follow it and never override it.
fn append_deliveries(state: &mut RunScratchState, steered: &[String], board_notes: &str) {
	if !steered.is_empty() {
		notify::append_notice(
			&mut state.pending_tail_notice,
			&notify::steering_directive_block(steered),
		);
	}
	if !board_notes.is_empty() {
		notify::append_notice(&mut state.pending_tail_notice, board_notes);
	}
}

/// Append a witness nudge to the pending tail notice, closing with the goal a worker is
/// serving when one was carried and the notice does not already say it.
fn append_nudge(state: &mut RunScratchState, nudge: &str, goal: Option<&str>) {
	let mut text = nudge.to_string();
	if let Some(goal) = goal
		&& !state.goal_in_pending_notice
	{
		text.push_str("\n\n");
		text.push_str(&notify::goal_sentence(goal));
		state.goal_in_pending_notice = true;
	}
	notify::append_notice(&mut state.pending_tail_notice, &text);
}

/// Append the ninety-percent dollar warnings the run has not said yet: one for the task's own
/// dollar cap and one for the session's, each said once, each naming what is left in dollars.
///
/// The notice rides the same pending tail the soft landing's synthesis notice and the steering
/// directives use, so it reaches the model between turns; a dollar cap itself is read before
/// each step and can be overshot by at most one call, which is exactly why the worker hears
/// about it at ninety percent instead.
fn append_cost_warnings(
	state: &mut RunScratchState,
	task: Option<(f64, f64)>,
	session: Option<(f64, f64)>,
) {
	if let Some((used, cap)) = task
		&& !state.task_cost_warned
		&& cap > 0.0
		&& used >= 0.9 * cap
	{
		notify::append_notice(
			&mut state.pending_tail_notice,
			&notify::cost_warning("task", used, cap),
		);
		state.task_cost_warned = true;
	}
	if let Some((used, cap)) = session
		&& !state.session_cost_warned
		&& cap > 0.0
		&& used >= 0.9 * cap
	{
		notify::append_notice(
			&mut state.pending_tail_notice,
			&notify::cost_warning("session", used, cap),
		);
		state.session_cost_warned = true;
	}
}

/// Append the standalone goal restatement on the turns the config asks for, unless the
/// pending notice already carries the goal, so a turn says it at most once.
fn append_goal_restatement(
	state: &mut RunScratchState,
	turn: usize,
	goal: Option<&str>,
	every_turns: usize,
) {
	if let Some(goal) = goal
		&& turn > 1
		&& every_turns > 0
		&& turn.is_multiple_of(every_turns)
		&& !state.goal_in_pending_notice
	{
		notify::append_notice(&mut state.pending_tail_notice, &notify::goal_restated(goal));
		state.goal_in_pending_notice = true;
	}
}

/// Take the pending tail notice for the next dispatch, clearing the goal-said marker with it.
fn take_tail_notice(state: &mut RunScratchState) -> Option<String> {
	state.goal_in_pending_notice = false;
	state.pending_tail_notice.take()
}

impl AgentHook for BudgetEnforcementHook {
	fn name(&self) -> Option<String> {
		Some("loop_budget_enforcement".to_string())
	}

	fn observes(&self, kind: StepEventKind) -> bool {
		matches!(
			kind,
			StepEventKind::CompletionDispatch | StepEventKind::ToolDispatch
		)
	}

	async fn on_completion_call(
		&self,
		ctx: &HookContext,
		event: CompletionCallEvent<'_>,
	) -> CompletionCallAction {
		let (max_turns, max_tokens, max_cost_usd, max_session_cost_usd, soft_landing) =
			self.effective_limits();
		let steered = if event.turn > 1 {
			self.drain_steering_directives().await
		} else {
			Vec::new()
		};
		let board_notes = if event.turn > 1 {
			self.drain_board_notes(event.turn)
		} else {
			String::new()
		};

		let session_spent_base = self.shared().session_cost_usd();
		let is_orchestrator = matches!(self.scope, HookScope::Orchestrator { .. });

		let decision = ctx.scratchpad().update(|state: &mut RunScratchState| {
			if state.synthesis_dispatched {
				let reason = state
					.exhausted_reason
					.clone()
					.unwrap_or_else(|| "execution budget exhausted".to_string());
				return Err(reason);
			}

			// For orchestrator runs, `shared.session_cost_usd()` is updated at end-of-turn,
			// so live session spend during an active turn is `base + state.cost_usd`.
			// Subagents record each step directly to `shared`.
			let live_session_cost = if is_orchestrator {
				session_spent_base + state.cost_usd
			} else {
				session_spent_base
			};

			if event.turn == 1
				&& let Some(cap) = max_session_cost_usd
				&& live_session_cost >= cap
			{
				return Err(notify::session_start_reason(live_session_cost, cap));
			}

			let triggered = if event.turn > max_turns {
				Some(notify::turn_reason(max_turns))
			} else if event.turn > 1
				&& let Some(tok_cap) = max_tokens
				&& state.tokens_used >= tok_cap
			{
				Some(notify::token_reason(state.tokens_used, tok_cap))
			} else if event.turn > 1
				&& let Some(cost_cap) = max_cost_usd
				&& state.cost_usd >= cost_cap
			{
				Some(notify::turn_spend_reason(state.cost_usd, cost_cap))
			} else if event.turn > 1
				&& let Some(sess_cap) = max_session_cost_usd
				&& live_session_cost >= sess_cap
			{
				Some(notify::session_spend_reason(live_session_cost, sess_cap))
			} else {
				None
			};

			if let Some(reason) = triggered {
				state.exhausted_reason = Some(reason.clone());
				if !soft_landing {
					return Err(reason);
				}
				state.synthesis_dispatched = true;
				state.pending_tail_notice = Some(notify::synthesis_notice(&reason, &steered));
				return Ok(Some((reason, true)));
			}

			if !steered.is_empty() || !board_notes.is_empty() {
				append_deliveries(state, &steered, &board_notes);
			}
			// The caps above stop a run; these only say: one notice each, once a run passes
			// ninety percent of a dollar cap, naming what is left while there is time to wrap up.
			append_cost_warnings(
				state,
				max_cost_usd.map(|cap| (state.cost_usd, cap)),
				max_session_cost_usd.map(|cap| (live_session_cost, cap)),
			);
			if let Some(goal) = self.task_goal() {
				let every_turns = swarm_config_snapshot().goal_restate_turns;
				append_goal_restatement(state, event.turn, Some(goal), every_turns);
			}
			Ok(None)
		});

		match decision {
			Err(stop_reason) => {
				if is_orchestrator {
					self.shared().set_last_exhausted_note(stop_reason.clone());
				}
				self.emit_event(BudgetStepEvent::BudgetTriggered {
					reason: stop_reason.clone(),
					soft_landing: false,
				});
				CompletionCallAction::stop(stop_reason)
			}
			Ok(Some((reason, _))) => {
				if is_orchestrator {
					self.shared().set_last_exhausted_note(reason.clone());
				}
				self.emit_event(BudgetStepEvent::BudgetTriggered {
					reason,
					soft_landing: true,
				});
				let active = Vec::<String>::new();
				self.shared().set_effective_active_tools(active.clone());
				CompletionCallAction::patch(RequestPatch::new().active_tools(active))
			}
			Ok(None) => {
				if let HookScope::Subagent {
					active_tools: Some(tools),
					..
				} = &self.scope
				{
					self.shared().set_effective_active_tools(tools.clone());
					return CompletionCallAction::patch(
						RequestPatch::new().active_tools(tools.clone()),
					);
				}
				if let HookScope::Orchestrator { model } = &self.scope {
					let swarm_cfg = swarm_config_snapshot();
					let root_mcp = refinery_mcp::root_mcp_exposure();
					let tools = root_allowed_tool_names_for_model(
						swarm_cfg.mode,
						&swarm_cfg,
						&root_mcp,
						model,
					);
					self.shared().set_effective_active_tools(tools.clone());
					return CompletionCallAction::patch(
						RequestPatch::new().active_tools(tools),
					);
				}
				CompletionCallAction::continue_run()
			}
		}
	}

	async fn on_dispatch(
		&self,
		ctx: &HookContext,
		event: DispatchEvent<'_>,
	) -> DispatchAction {
		if let EffectKind::ToolCall { name, .. } = event.kind {
			if let HookScope::Subagent {
				active_tools: Some(tools),
				..
			} = &self.scope
				&& !tools.iter().any(|t| t == name)
			{
				return DispatchAction::skip(format!(
					"Tool `{name}` is withheld by the subagent's tool policy."
				));
			}
			if let HookScope::Orchestrator { model } = &self.scope {
				let swarm_cfg = swarm_config_snapshot();
				let root_mcp = refinery_mcp::root_mcp_exposure();
				let allowed = root_allowed_tool_names_for_model(
					swarm_cfg.mode,
					&swarm_cfg,
					&root_mcp,
					model,
				);
				if !allowed.iter().any(|t| t == name) {
					if swarm_cfg.mode == OrchestratorMode::Mayor {
						return DispatchAction::skip(format!(
							"Tool `{name}` is withheld in Mayor mode — delegate edits and Cargo verification to Polecats via `swarm_orchestrate` or `delegate_task`."
						));
					} else {
						return DispatchAction::skip(format!(
							"Tool `{name}` is withheld by the active role/model tool policy."
						));
					}
				}
			}
		}

		let EffectKind::Completion { request, stream } = event.kind else {
			return DispatchAction::proceed();
		};

		// Smooth parallel subagent completion bursts when a recent 429 armed the global pacer.
		if matches!(self.scope, HookScope::Subagent { .. })
			&& let Some(delay) = GLOBAL_RATE_PACER.required_pacing_delay()
		{
			tokio::time::sleep(delay).await;
		}

		let notice = ctx
			.scratchpad()
			.update(|state: &mut RunScratchState| take_tail_notice(state));

		let ccfg = GLOBAL_COMPACTION.snapshot();
		let needs_context_relief =
			estimate_arc_history_tokens(&request.chat_history) >= ccfg.intra_turn_prune_tokens;

		if notice.is_some() || needs_context_relief {
			let mut patched_req = (**request).clone();
			if needs_context_relief {
				let mut plain_msgs: Vec<Message> = patched_req
					.chat_history
					.iter()
					.map(|m| (**m).clone())
					.collect();
				let mut opts = PruneOptions::from_config(&ccfg);
				opts.keep_recent_tool_turns = opts.keep_recent_tool_turns.max(1);
				let stats = prune_messages_in_place_with_options(&mut plain_msgs, &opts);
				if !stats.is_empty() {
					patched_req.chat_history = plain_msgs.into_iter().map(Arc::new).collect();
				}
			}
			if let Some(tail_text) = notice {
				patched_req
					.chat_history
					.push(Arc::new(Message::user(tail_text)));
			}
			return DispatchAction::patch(EffectKind::Completion {
				request: Arc::new(patched_req),
				stream: *stream,
			});
		}

		DispatchAction::proceed()
	}

	async fn on_outcome(&self, ctx: &HookContext, event: OutcomeEvent<'_>) -> OutcomeAction {
		if !matches!(self.scope, HookScope::Subagent { .. }) {
			return OutcomeAction::proceed();
		}
		let Some(tool_name) = event.tool_name() else {
			return OutcomeAction::proceed();
		};
		let raw_args = event.tool_args().unwrap_or("");

		let (is_error, maybe_text) = match event.tool_result() {
			Some(tr) => {
				let err = tr.is_error();
				let txt = tr
					.clone()
					.into_result()
					.ok()
					.and_then(|out| out.as_text().map(str::to_string));
				(err, txt)
			}
			None => (event.outcome.is_err(), None),
		};

		if let Some(txt) = &maybe_text
			&& (notify::is_escalation_signal(txt) || notify::is_final_report(txt))
		{
			return OutcomeAction::stop(txt.clone());
		}

		if swarm_config_snapshot().witness_enabled {
			let verdict = ctx.scratchpad().update(|state: &mut RunScratchState| {
				self.observe_witness_outcome(state, tool_name, raw_args, is_error)
			});

			if let WitnessVerdict::Abort(reason) = verdict {
				return OutcomeAction::stop(reason);
			}
		}

		OutcomeAction::proceed()
	}

	async fn on_model_turn_finished(
		&self,
		ctx: &HookContext,
		event: ModelTurnFinished<'_>,
	) -> ModelTurnAction {
		let summary = TurnUsageSummary::from_usage(&event.usage);
		let (step_tokens, step_cost) = step_usage(&summary);
		let model = match &self.scope {
			HookScope::Orchestrator { model } => model,
			HookScope::Subagent { model, .. } => model,
		};

		ctx.scratchpad().update(|state: &mut RunScratchState| {
			state.tokens_used = state.tokens_used.saturating_add(step_tokens);
			if step_cost.is_finite() && step_cost > 0.0 {
				state.cost_usd += step_cost;
			}
			// A call that names no price is not in the run's dollar total and cannot reach the
			// cap, so the session is told once, and every such call is counted for the totals.
			if unpriced(&summary) {
				self.shared().record_unpriced_request();
				if warn_unpriced_once(state, model, true) {
					self.shared()
						.set_unpriced_notice(notify::unpriced_notice(model.as_str()));
				}
			}
		});

		if matches!(self.scope, HookScope::Subagent { .. }) {
			self.shared().record_spend(step_cost, step_tokens);
			let (max_turns, _, _, _, _) = self.effective_limits();
			self.emit_event(BudgetStepEvent::TurnFinished {
				turn: event.turn,
				max_turns,
				usage: summary,
			});
		}

		ModelTurnAction::continue_run()
	}
}

#[cfg(test)]
mod tests;
