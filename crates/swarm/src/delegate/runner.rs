//! Subagent execution runner: concurrency gating, agent driving, telemetry, retries, and steering.
//!
//! [`run_briefed`] is the lighter half of the runner: a leaf run whose instructions, tools and
//! limits the caller wrote, with no role, no worktree and no mutation. A side of a wargame and an
//! after-action leaf are briefed runs; a delegated worker is not.

use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use rig::{
	agent::Agent,
	tool::{RegisteredTool, ToolExecutionError},
};

use crate::worktree::{
	capture_host_baseline, diff_host_baseline, inspect_uncommitted_worktree,
	normalize_repo_changed_path, run_git, take_worktree_commit_snapshot,
};
use refinery_base::ModelSpec;
use refinery_base::swarm_config_snapshot;
use refinery_base::{
	dotenv::Env,
	llm_retry::{GLOBAL_RATE_PACER, LlmErrorKind, classify_llm_error, compute_backoff_delay},
};
use refinery_budget::FINAL_MARKER;
use refinery_budget::{
	BudgetEnforcementHook, BudgetStepEvent, RetryCarry, SubagentRunLimits, active_budget,
};
use refinery_models::model::{RunKind, build_agent_with_hook};
use refinery_toolpack::mounting::mount;
use refinery_tools::{
	session::{SessionScope, spawn_with_session_scope},
	workspace::{
		SwarmTaskContext, WORKSPACE_ROOT, WorkerVerificationState,
		current_interactive_session, with_task_workspace,
	},
};

use super::control::SUBAGENT_HANDLES;
use super::finish::finish_subagent_with_evidence;
use super::outcome::{WorkerFailure, WorkerOutcome};
use super::spec::{PreparedSubagent, SubagentSpec, prepare_subagent_launch};
use super::state::{
	ACTIVE_SUBAGENTS, NEXT_TASK_ID, QUEUED_SUBAGENTS, SUBAGENT_EVENT_TX, SUBAGENT_RECORDS,
	SUBAGENT_SEMAPHORE, SubagentNotification, SubagentRecord, get_subagent_record,
	record_subagent_retry, record_turn_telemetry, register_subagent_record,
	update_subagent_revision_metadata,
};

pub(super) struct SubagentExecReport {
	pub(super) task_id: usize,
	pub(super) role: &'static str,
	pub(super) model: String,
	pub(super) output: String,
}

/// Git's own count of the commits `head` holds over `base` in `git_root`.
///
/// Whether a worker's branch holds a commit over its base is read from git at the finish
/// boundary, through the plumbing the worktree code already uses; the worker's word is never
/// asked. `None` says git could not be asked, so nothing is claimed either way.
fn commits_over_base(git_root: &Path, base: &str, head: &str) -> Option<u64> {
	run_git(
		git_root,
		&["rev-list", "--count", &format!("{base}..{head}")],
	)
	.ok()
	.and_then(|raw| raw.trim().parse::<u64>().ok())
}

/// Measure the finished worker's branch against its base and record emptiness on its record.
fn mark_empty_branch_over_base(
	task_id: usize,
	git_root: &Path,
	base: &str,
	head: Option<&str>,
) {
	if let Some(head) = head
		&& commits_over_base(git_root, base, head) == Some(0)
	{
		super::state::mark_empty_branch(task_id, base);
	}
}

pub(super) async fn run_single_subagent(
	spec: SubagentSpec,
	env: &Env,
) -> Result<SubagentExecReport, ToolExecutionError> {
	let prepared = prepare_subagent_launch(spec, false)?;
	drive_subagent_execution(prepared, env).await
}

pub(super) async fn drive_subagent_execution(
	mut prepared: PreparedSubagent,
	env: &Env,
) -> Result<SubagentExecReport, ToolExecutionError> {
	let task_id = prepared.task_id;
	let background = prepared.background;
	let task_worktree = prepared.task_worktree.clone();
	let assignment = prepared.convoy_assignment.clone();
	let scope = prepared.scope.clone();
	// Freeze the launch envelope into this worker's task context before any nested delegation.
	let autonomy = prepared.autonomy;
	let base_revision = prepared.base_revision.clone();
	let worker_mutates = prepared.swarm_role.mutates_workspace();
	let mutates_host = worker_mutates && task_worktree.is_none();
	let reservation = prepared.reservation.take();

	let host_baseline = if mutates_host {
		capture_host_baseline(&WORKSPACE_ROOT)
	} else {
		None
	};

	let workspace = task_worktree
		.as_ref()
		.map(|wt| wt.worktree_crate_root.clone());
	let mut context = SwarmTaskContext::new_root(prepared.depth, prepared.max_depth)
		.with_scope(scope.clone())
		.with_autonomy(autonomy)
		.with_role(prepared.role);
	context.tool_policy = prepared.effective_policy.clone();
	context.task_id = Some(task_id);
	if let Some(assignment) = &assignment {
		context.convoy_id = Some(assignment.convoy_id.clone());
		context.convoy_task_id = Some(assignment.task_id.clone());
		// A spawn's process-group record is fenced against the attempt it belongs to.
		context.convoy_attempt = Some(assignment.attempt);
	}
	if let Some(worktree) = &task_worktree {
		context.branch = Some(worktree.branch.clone());
	}
	if let Some(workspace) = workspace {
		context = context.with_worktree(workspace);
	}

	let verification_root = context.root.clone();
	let verification_tracker = context.verify.clone();
	let (inner_result, elapsed_ms) =
		with_task_workspace(context, drive_subagent_execution_inner(prepared, env)).await;
	// The task is over, however it ended: its pad dies with it, so the run's own memory of a
	// finished worker never lingers.
	refinery_tools::run_state::release_task(task_id);
	let verification = verification_tracker.worker_evidence_at(&verification_root);
	let budget_stop = get_subagent_record(task_id).and_then(|r| r.budget_exhausted);

	let host_snapshot = if mutates_host {
		diff_host_baseline(&WORKSPACE_ROOT, host_baseline.as_ref())
	} else {
		None
	};

	// Release the active mutation reservation and any host write lease before Convoy completion
	// potentially dispatches dependent next-wave workers.
	drop(reservation);

	// One typed outcome drives both the subagent registry and the Convoy completion path.
	let outcome = match &inner_result {
		Ok(_) if budget_stop.is_some() => WorkerOutcome::Failed(format!(
			"budget_exhausted: {}",
			budget_stop.as_deref().unwrap_or("execution budget reached")
		)),
		Ok(_)
			if worker_mutates
				&& verification.mutations
				&& verification.state != WorkerVerificationState::Passed =>
		{
			WorkerOutcome::Failed(format!(
				"unverified worker output: current full cargo_verify evidence is {:?}",
				verification.state
			))
		}
		Ok((_, _, output)) => WorkerOutcome::Completed(output.clone()),
		Err(WorkerFailure::Failed(error)) => WorkerOutcome::Failed(error.clone()),
		Err(WorkerFailure::Cancelled) => WorkerOutcome::Cancelled,
	};
	if matches!(outcome, WorkerOutcome::Cancelled)
		&& let Some(assignment) = &assignment
	{
		// The attempt ended cancelled: its notes are dropped with it, so they never reach
		// another worker, and its questions expire, for no one can answer them now.
		crate::board::drop_task_notes(&assignment.convoy_id, &assignment.task_id);
		crate::board::expire_questions_for_target(&assignment.convoy_id, task_id);
	}

	let git_note = crate::runtime::finish_delegated_worker(
		task_id,
		assignment,
		task_worktree.clone(),
		outcome.clone(),
		env,
	)
	.await;

	if let Some(wt) = &task_worktree {
		let snap = take_worktree_commit_snapshot(&wt.branch)
			.unwrap_or_else(|| inspect_uncommitted_worktree(wt));
		let changed_files: Vec<String> = snap
			.changed_files
			.iter()
			.map(|p| normalize_repo_changed_path(&WORKSPACE_ROOT, p))
			.collect();
		let off_scope_files = scope.off_scope_files_rel(&changed_files);
		// The task may rightly have ended with no change, but the fact is the harness's to say:
		// the record carries it, and every read of the worker names the empty branch.
		mark_empty_branch_over_base(
			task_id,
			&wt.worktree_git_root,
			&snap.base_revision,
			snap.head_revision.as_deref(),
		);
		update_subagent_revision_metadata(
			task_id,
			Some(snap.base_revision),
			snap.head_revision,
			changed_files,
			off_scope_files,
			snap.diff_stat,
		);
	} else if let Some(snap) = host_snapshot {
		let changed_files: Vec<String> = snap
			.changed_files
			.iter()
			.map(|p| normalize_repo_changed_path(&WORKSPACE_ROOT, p))
			.collect();
		let off_scope_files = scope.off_scope_files_rel(&changed_files);
		let base_opt = if snap.base_revision.is_empty() {
			base_revision
		} else {
			Some(snap.base_revision)
		};
		update_subagent_revision_metadata(
			task_id,
			base_opt,
			snap.head_revision,
			changed_files,
			off_scope_files,
			snap.diff_stat,
		);
	} else if base_revision.is_some() {
		update_subagent_revision_metadata(
			task_id,
			base_revision.clone(),
			base_revision,
			Vec::new(),
			Vec::new(),
			None,
		);
	}

	finish_subagent_with_evidence(
		task_id,
		outcome.clone(),
		elapsed_ms,
		background,
		verification,
	);
	let delivery_failure = match &outcome {
		WorkerOutcome::Failed(error) if inner_result.is_ok() => Some(error.clone()),
		_ => None,
	};

	let mut result = match delivery_failure {
		Some(error) => Err(WorkerFailure::Failed(error)),
		None => inner_result,
	}
	.map_err(|failure| match failure {
		WorkerFailure::Failed(error) => ToolExecutionError::other(error),
		WorkerFailure::Cancelled => ToolExecutionError::other("subagent was cancelled"),
	});
	if !git_note.is_empty()
		&& let Ok((_, _, output)) = &mut result
	{
		output.push_str("\n\n");
		output.push_str(&git_note);
	}
	result.map(|(role, model, output)| SubagentExecReport {
		task_id,
		role,
		model,
		output,
	})
}

async fn drive_subagent_execution_inner(
	mut prepared: PreparedSubagent,
	env: &Env,
) -> (Result<(&'static str, String, String), WorkerFailure>, u64) {
	let task_id = prepared.task_id;
	let role = prepared.role;
	let model_spec = prepared.model_spec;

	// 1. Wait for concurrency permit or cancellation while queued. The runner, not the control
	// signal, owns the queued counter decrement and the terminal transition.
	let permit = tokio::select! {
		biased;
		_ = prepared.cancel_rx.changed() => {
			QUEUED_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
			return (Err(WorkerFailure::Cancelled), 0);
		}
		p = SUBAGENT_SEMAPHORE.acquire() => match p {
			Ok(p) => p,
			Err(e) => {
				QUEUED_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
				return (
					Err(WorkerFailure::Failed(format!("semaphore error: {e}"))),
					0,
				);
			}
		}
	};

	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
	ACTIVE_SUBAGENTS.fetch_add(1, Ordering::SeqCst);

	if let Ok(mut records) = SUBAGENT_RECORDS.write()
		&& let Some(r) = records.iter_mut().find(|r| r.id == task_id)
	{
		r.status = "running".to_string();
	}
	let _ = SUBAGENT_EVENT_TX.send(SubagentNotification::Started { id: task_id });

	let start = Instant::now();
	let role_preamble = crate::subagent_role_preamble(
		prepared.swarm_role,
		prepared.depth,
		prepared.max_depth,
		prepared.task_worktree.is_some(),
	);
	// Skills named for the task go into the instructions, where pruning and compaction leave them.
	let system_prompt = if prepared.skills.is_empty() {
		role_preamble
	} else {
		let bodies = refinery_skills::bodies(
			&refinery_tools::workspace::workspace_root(),
			&prepared.skills,
		)
		.unwrap_or_else(|error| {
			format!("\n\n(the skills named for this task could not be read: {error})")
		});
		format!("{role_preamble}{bodies}")
	};
	let mut effective_prompt = prepared.prompt;
	while let Ok(directive) = prepared.steer_rx.try_recv() {
		effective_prompt.push_str("\n\n[STEERING DIRECTIVE]: ");
		effective_prompt.push_str(&directive);
	}

	let steer_shared = Arc::new(tokio::sync::Mutex::new(prepared.steer_rx));
	let on_step: Arc<dyn Fn(BudgetStepEvent) + Send + Sync> = Arc::new(move |ev| match ev {
		BudgetStepEvent::TurnFinished {
			turn,
			max_turns,
			usage,
		} => {
			let elapsed_ms = start.elapsed().as_millis() as u64;
			let (delta_tokens, delta_cached_tokens, delta_cost_usd) =
				record_turn_telemetry(task_id, turn, max_turns, &usage, elapsed_ms);

			let _ = SUBAGENT_EVENT_TX.send(SubagentNotification::Progress {
				id: task_id,
				delta_tokens,
				delta_cached_tokens,
				delta_cost_usd,
			});
		}
		BudgetStepEvent::BudgetTriggered {
			reason,
			soft_landing,
		} => {
			if let Ok(mut records) = SUBAGENT_RECORDS.write()
				&& let Some(r) = records.iter_mut().find(|r| r.id == task_id)
			{
				let mode = if soft_landing {
					"graceful synthesis"
				} else {
					"hard stop"
				};
				r.budget_exhausted = Some(format!("{reason} ({mode})"));
			}
		}
		BudgetStepEvent::Witness { verdict } => {
			if let Ok(mut records) = SUBAGENT_RECORDS.write()
				&& let Some(r) = records.iter_mut().find(|r| r.id == task_id)
			{
				r.witness = Some(verdict);
			}
		}
	});

	let engine_max_turns = prepared.limits.max_turns.saturating_add(2);
	// What the task's attempts spend and commit together: the hook seeds each attempt with
	// what the finished ones spent, keeps what this one spends for the next, and carries the
	// failed attempt's turns into the retry, so the task's caps bound all of its attempts and
	// the model continues rather than repeats. The carry is armed and disarmed by the retry
	// loop itself, so the steering follow-up below begins as it always did.
	let carry = Arc::new(RetryCarry::default());
	let mut hook = BudgetEnforcementHook::subagent(
		active_budget(),
		prepared.limits,
		Some(steer_shared.clone()),
		Some(on_step),
		model_spec.clone(),
	)
	.with_active_tools(prepared.exposure_plan.active_tools())
	.with_goal(prepared.goal.take())
	.with_retry_carry(Arc::clone(&carry));
	// A convoy worker reads its board's notes between turns, after the lead's steering: the
	// hook appends what the board returns, and nothing reads that block as an instruction.
	if let Some(assignment) = prepared.convoy_assignment.as_ref() {
		let convoy = assignment.convoy_id.clone();
		hook = hook.with_board_notes(Arc::new(move |turn| {
			crate::board::between_turns(task_id, &convoy, turn)
		}));
	}
	let tool_server = prepared.exposure_plan.build_server();
	let agent = build_agent_with_hook(
		env,
		&model_spec,
		&system_prompt,
		tool_server,
		engine_max_turns,
		RunKind::worker(prepared.role),
		hook,
	);

	let mut res = prompt_with_retries(
		&agent,
		effective_prompt.clone(),
		prepared.cancel_rx.clone(),
		task_id,
		env.reply_limit(),
		Arc::clone(&carry),
	)
	.await;

	if res.is_ok() {
		let mut late_directives = Vec::new();
		{
			let mut guard = steer_shared.lock().await;
			while let Ok(d) = guard.try_recv() {
				late_directives.push(d);
			}
		}
		if !late_directives.is_empty() {
			let steer_msg = format!(
				"Additional steering directives received from orchestrator/user:\n{}\nPlease adapt and provide final synthesis.",
				late_directives.join("\n")
			);
			let follow_fut = agent.prompt(steer_msg);
			let follow_res = tokio::select! {
				biased;
				_ = prepared.cancel_rx.changed() => Err(WorkerFailure::Cancelled),
				r = follow_fut => r.map(|o| o.output()).map_err(|e| WorkerFailure::Failed(format!("subagent steering failed: {e}"))),
			};
			if let Ok(follow_output) = follow_res {
				res = Ok(follow_output);
			}
		}
	}

	let elapsed_ms = start.elapsed().as_millis() as u64;
	drop(permit);

	ACTIVE_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
	let mut output_res = res;
	if let Ok(ref mut text) = output_res
		&& let Some(rec) = get_subagent_record(task_id)
		&& let Some(exhausted) = rec.budget_exhausted
	{
		text.push_str(&format!("\n\n[subagent note: {exhausted}]"));
	}

	let model_name = model_spec.as_str().to_string();
	(output_res.map(|text| (role, model_name, text)), elapsed_ms)
}

// ---------------------------------------------------------------------------------------
// Briefed runs
// ---------------------------------------------------------------------------------------

/// One brief for [`run_briefed`]: what the run reads, what it may call, and what it may spend.
pub struct Brief {
	/// The label the ledger and `/usage` record this run's calls under, as `blue` or `analyst`.
	pub label: Cow<'static, str>,
	/// The instructions the caller wrote: who the run is, what it argues, and how it ends.
	pub instructions: String,
	/// The task prompt handed to the agent.
	pub prompt: String,
	/// The typed tools the caller built and mounted itself, before the named ones. A side's
	/// `make_move` is one: it is a per-game tool, not a native one.
	pub extra_tools: Vec<RegisteredTool>,
	/// Native tool names, mounted in order after the caller's own.
	pub tools: Vec<Cow<'static, str>>,
	/// The model to run on. None runs on the configured `lead_model`.
	pub model: Option<ModelSpec>,
	/// The run's own limits: its turns, and what it may spend of the game's cap.
	pub limits: SubagentRunLimits,
}

/// What a briefed run came back with.
pub struct BriefedReport {
	/// The run's whole output, as the prompt returned it.
	pub output: String,
	/// The text after [`FINAL_MARKER`], when a tool ended the run with one. This is the report.
	pub final_report: Option<String>,
	/// What the run is recorded as having cost.
	pub cost_usd: f64,
	/// The tokens the run read and wrote, as the provider counted them. A server that prices
	/// nothing still counts these, so a run on one can be bounded and read.
	pub tokens_used: u64,
	/// How many of those tokens the provider's prompt cache served.
	pub cached_tokens: u64,
}

impl BriefedReport {
	/// A run that never got going: the sentence says why.
	fn failed(error: String) -> Self {
		Self {
			output: error,
			final_report: None,
			cost_usd: 0.0,
			tokens_used: 0,
			cached_tokens: 0,
		}
	}
}

/// Drive one briefed run: the caller's instructions and tools, a subagent budget, a ledger label,
/// spawned under the caller's interactive session so a tool that asks still asks, and recorded in
/// the pool so `/tasks` shows it.
pub fn run_briefed<'a>(
	brief: Brief,
	env: &'a Env,
) -> refinery_base::BoxedFuture<'a, BriefedReport> {
	std::boxed::Box::pin(run_briefed_chain(brief, env))
}

async fn run_briefed_chain(brief: Brief, env: &Env) -> BriefedReport {
	// A test comes here with no registry built before it.
	#[cfg(test)]
	super::test_mounting::arm();
	// The scope is captured on the caller's task, where a tab's locals are installed, and the
	// run is spawned under it: from there `shell` still asks and the ledger writes to the tab.
	let scope = SessionScope::capture();
	let owned_env = env.clone();
	let run = async move { drive_briefed(brief, &owned_env).await };
	match spawn_with_session_scope(scope, run).await {
		Ok(report) => report,
		Err(error) => BriefedReport::failed(format!("briefed run failed to join: {error}")),
	}
}

/// The engine side of [`run_briefed`], without the spawn: one side of a turn, in parallel with
/// the others through the caller's tasks.
async fn drive_briefed(brief: Brief, env: &Env) -> BriefedReport {
	let task_id = NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed);
	let model_spec = brief
		.model
		.clone()
		.unwrap_or_else(|| swarm_config_snapshot().lead_model);
	let interactive_session = current_interactive_session();

	QUEUED_SUBAGENTS.fetch_add(1, Ordering::SeqCst);
	register_subagent_record(SubagentRecord {
		id: task_id,
		role: brief.label.to_string(),
		model: model_spec.to_string(),
		prompt: brief.prompt.clone(),
		status: "queued".to_string(),
		interactive_session,
		max_turns: brief.limits.max_turns,
		..Default::default()
	});
	let _ = SUBAGENT_EVENT_TX.send(SubagentNotification::Queued { id: task_id });

	// Cancellation and steering ride the same handles a delegated worker's do, so `/tasks` can
	// reach a side that will not end.
	let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
	let (steer_tx, steer_rx) = tokio::sync::mpsc::unbounded_channel();
	if let Ok(mut handles) = SUBAGENT_HANDLES.write() {
		handles.push((
			task_id,
			super::control::SubagentControlHandle {
				cancel_tx,
				steer_tx,
			},
		));
	}

	let start = Instant::now();
	// One permit, as any leaf: at most as many sides run at once as the pool allows.
	let permit = SUBAGENT_SEMAPHORE.acquire().await;
	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
	ACTIVE_SUBAGENTS.fetch_add(1, Ordering::SeqCst);
	if let Ok(mut records) = SUBAGENT_RECORDS.write()
		&& let Some(r) = records.iter_mut().find(|r| r.id == task_id)
	{
		r.status = "running".to_string();
	}
	let _ = SUBAGENT_EVENT_TX.send(SubagentNotification::Started { id: task_id });

	let steer_shared = Arc::new(tokio::sync::Mutex::new(steer_rx));
	let on_step: Arc<dyn Fn(BudgetStepEvent) + Send + Sync> = Arc::new(move |ev| match ev {
		BudgetStepEvent::TurnFinished {
			turn,
			max_turns,
			usage,
		} => {
			let _ = record_turn_telemetry(task_id, turn, max_turns, &usage, 0);
		}
		BudgetStepEvent::Witness { verdict } => {
			if let Ok(mut records) = SUBAGENT_RECORDS.write()
				&& let Some(r) = records.iter_mut().find(|r| r.id == task_id)
			{
				r.witness = Some(verdict);
			}
		}
		BudgetStepEvent::BudgetTriggered { reason, .. } => {
			if let Ok(mut records) = SUBAGENT_RECORDS.write()
				&& let Some(r) = records.iter_mut().find(|r| r.id == task_id)
			{
				r.budget_exhausted = Some(reason);
			}
		}
	});

	let engine_max_turns = brief.limits.max_turns.saturating_add(2);
	// What the task's attempts spend and commit together, as a delegated worker's do: the
	// hook seeds each attempt with what the finished ones spent, keeps what this one spends
	// for the next, and carries the failed attempt's turns into the retry.
	let carry = Arc::new(RetryCarry::default());
	let hook = BudgetEnforcementHook::subagent(
		active_budget(),
		brief.limits.clone(),
		Some(Arc::clone(&steer_shared)),
		Some(Arc::clone(&on_step)),
		model_spec.clone(),
	)
	.with_retry_carry(Arc::clone(&carry));
	let mut server = rig::tool::server::ToolServer::new();
	for tool in brief.extra_tools {
		server = server.registered_tool(tool);
	}
	for name in &brief.tools {
		server = mount(server, name);
	}
	let agent = build_agent_with_hook(
		env,
		&model_spec,
		&brief.instructions,
		server.run(),
		engine_max_turns,
		RunKind::briefed(brief.label.clone()),
		hook,
	);

	let mut res = prompt_with_retries(
		&agent,
		brief.prompt.clone(),
		cancel_rx,
		task_id,
		env.reply_limit(),
		Arc::clone(&carry),
	)
	.await;

	// Anything the referee or the user said while the run was on its way goes in now, as it does
	// for a delegated worker.
	if res.is_ok() {
		let mut late_directives = Vec::new();
		{
			let mut guard = steer_shared.lock().await;
			while let Ok(d) = guard.try_recv() {
				late_directives.push(d);
			}
		}
		if !late_directives.is_empty() {
			let steer_msg = format!(
				"Additional directives received while your run was on its way:\n{}\nAdapt your final answer.",
				late_directives.join("\n")
			);
			if let Ok(output) = agent.prompt(steer_msg).await {
				res = Ok(output.output());
			}
		}
	}

	let elapsed_ms = start.elapsed().as_millis() as u64;
	drop(permit);
	ACTIVE_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);

	let outcome = match &res {
		Ok(text) => WorkerOutcome::Completed(text.clone()),
		Err(WorkerFailure::Cancelled) => WorkerOutcome::Cancelled,
		Err(WorkerFailure::Failed(error)) => WorkerOutcome::Failed(error.clone()),
	};
	finish_subagent_with_evidence(task_id, outcome, elapsed_ms, false, Default::default());

	let output = match res {
		Ok(mut text) => {
			if let Some(rec) = get_subagent_record(task_id)
				&& let Some(exhausted) = rec.budget_exhausted
			{
				text.push_str(&format!("\n\n[subagent note: {exhausted}]"));
			}
			text
		}
		Err(WorkerFailure::Failed(error)) => error,
		Err(WorkerFailure::Cancelled) => "the run was cancelled".to_string(),
	};
	let final_report = output
		.split_once(FINAL_MARKER)
		.map(|(_, after)| after.trim_start().to_string());
	// One read of the record: what the run cost, the tokens it took, and how many of them the
	// provider's prompt cache served.
	let record = get_subagent_record(task_id);
	let cost_usd = record.as_ref().map_or(0.0, |rec| rec.cost_usd);
	let tokens_used = record.as_ref().map_or(0, |rec| rec.tokens_used);
	let cached_tokens = record.as_ref().map_or(0, |rec| rec.cached_tokens);

	BriefedReport {
		output,
		final_report,
		cost_usd,
		tokens_used,
		cached_tokens,
	}
}

/// How many more times a prompt is begun again after an attempt that took the whole reply limit
/// to fail.
const MOST_AGAIN: u32 = 1;

/// One prompt against `agent`, retried while the provider says to come back, until it answers, a
/// tool result ends the run with [`FINAL_MARKER`], or the run is cancelled.
///
/// A hook that saw the marker stopped the run, and the stop reaches here as a cancelled prompt
/// whose reason carries the tool result: the marker and its report are recovered out of that text
/// and returned as the run's answer. Every other error is classified and retried on its backoff
/// while it is transient and retries are left.
///
/// A reply that never came is one of those, and it takes `reply_limit` to find out, which is how
/// long the model's client waits before it gives a request up. The sentence rig has for it is
/// the sentence for a connection that was refused, so the clock tells the two apart: an attempt
/// that failed no sooner than that is begun again no more than [`MOST_AGAIN`] times. One more ask
/// rules out a connection that stuck, and a model too slow to answer in time is too slow the
/// second time.
///
/// The clock measures the whole attempt, so one that did some turns of work and then failed on a
/// quick error is held to the same two tries. A prompt begun again does not start over: what the
/// attempts spent is kept, so the task's dollar, token and turn caps bound them together, and
/// what the failed attempt committed is carried into the next one, so the model continues where
/// it stopped rather than repeating the work. An attempt that lost nothing — a failure before
/// its first turn — is begun again from the task's first prompt, as ever. The steering follow-up
/// a worker answers after all this begins on its own scratchpad and its own conversation, as it
/// always did: the carry is the loop's, and it is disarmed when the loop is over. With no limit
/// there is nothing to tell, and the retries are as they were.
async fn prompt_with_retries(
	agent: &Agent,
	prompt: String,
	cancel_rx: tokio::sync::watch::Receiver<bool>,
	task_id: usize,
	reply_limit: Option<Duration>,
	carry: Arc<RetryCarry>,
) -> Result<String, WorkerFailure> {
	carry.arm();
	let mut cancel_rx = cancel_rx;
	let mut retry_attempt = 0u32;
	let mut slow_failures = 0u32;
	let outcome = loop {
		let prompt_fut = begin_attempt(agent, &prompt, &carry);
		let started = Instant::now();
		let outcome = tokio::select! {
			biased;
			_ = cancel_rx.changed() => {
				break Err(WorkerFailure::Cancelled);
			}
			r = prompt_fut => r,
		};

		match outcome {
			Ok(resp) => {
				GLOBAL_RATE_PACER.note_success();
				break Ok(resp.output());
			}
			Err(err) => {
				let raw = err.to_string();
				if let Some(report) = refinery_budget::final_report_of(&raw) {
					break Ok(report);
				}
				let info = classify_llm_error(&raw);
				if info.kind == LlmErrorKind::RateLimited {
					GLOBAL_RATE_PACER.note_rate_limited();
				}
				let slow = reply_limit.is_some_and(|limit| started.elapsed() >= limit);
				if slow {
					slow_failures += 1;
				}
				let again = if slow {
					slow_failures <= MOST_AGAIN
				} else {
					retry_attempt < info.kind.max_retries().min(4)
				};
				if info.kind.is_retryable() && again {
					retry_attempt += 1;
					record_subagent_retry(task_id);
					let delay = compute_backoff_delay(&info, retry_attempt);
					let cancelled = tokio::select! {
						biased;
						_ = cancel_rx.changed() => true,
						() = tokio::time::sleep(delay) => false,
					};
					if cancelled {
						break Err(WorkerFailure::Cancelled);
					}
					continue;
				}
				break Err(WorkerFailure::Failed(format!(
					"subagent execution failed: {raw}"
				)));
			}
		}
	};
	carry.disarm();
	outcome
}

/// What one attempt of the loop begins with: when the carry holds a conversation the failed
/// attempt committed, the attempt continues it — its first call is the one the failed attempt
/// was about to make, with the turns before it as history. When there is nothing to carry,
/// the attempt is the task's first prompt, as the first attempt began it.
fn begin_attempt(agent: &Agent, prompt: &str, carry: &RetryCarry) -> rig::AgentRunner {
	match carry.resume_from() {
		Some((history, pending)) if !history.is_empty() => {
			agent.prompt(pending).history(history)
		}
		_ => agent.prompt(prompt.to_string()),
	}
}

#[cfg(test)]
mod tests;
