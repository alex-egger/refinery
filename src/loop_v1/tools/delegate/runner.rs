//! Subagent execution runner: concurrency gating, agent driving, telemetry, retries, and steering.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use rig::tool::ToolExecutionError;

use crate::loop_v1::{
	budget::{BudgetEnforcementHook, BudgetStepEvent, active_budget},
	dotenv::Env,
	llm_retry::{GLOBAL_RATE_PACER, LlmErrorKind, classify_llm_error, compute_backoff_delay},
	model::build_agent_with_hook,
	swarm::worktree::{
		capture_host_baseline, diff_host_baseline, inspect_uncommitted_worktree,
		normalize_repo_changed_path, take_worktree_commit_snapshot,
	},
	tools::workspace::{
		SwarmTaskContext, WORKSPACE_ROOT, WorkerVerificationState, with_task_workspace,
	},
};

use super::finish::finish_subagent_with_evidence;
use super::outcome::{WorkerFailure, WorkerOutcome};
use super::spec::{PreparedSubagent, SubagentSpec, prepare_subagent_launch};
use super::state::{
	ACTIVE_SUBAGENTS, QUEUED_SUBAGENTS, SUBAGENT_EVENT_TX, SUBAGENT_RECORDS,
	SUBAGENT_SEMAPHORE, SubagentNotification, get_subagent_record, record_subagent_retry,
	record_turn_telemetry, update_subagent_revision_metadata,
};

pub(super) struct SubagentExecReport {
	pub(super) task_id: usize,
	pub(super) role: &'static str,
	pub(super) model: String,
	pub(super) output: String,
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
		.with_autonomy(autonomy);
	context.tool_policy = prepared.effective_policy.clone();
	context.task_id = Some(task_id);
	if let Some(assignment) = &assignment {
		context.convoy_id = Some(assignment.convoy_id.clone());
		context.convoy_task_id = Some(assignment.task_id.clone());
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

	let git_note = crate::loop_v1::swarm::runtime::finish_delegated_worker(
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
	let _ = SUBAGENT_EVENT_TX.send(SubagentNotification::Started {
		id: task_id,
		role: role.to_string(),
		model: model_spec.to_string(),
	});

	let start = Instant::now();
	let role_preamble = crate::loop_v1::swarm::subagent_role_preamble(
		prepared.swarm_role,
		prepared.depth,
		prepared.max_depth,
		prepared.task_worktree.is_some(),
	);
	// Skills named for the task go into the instructions, where pruning and compaction leave them.
	let system_prompt = if prepared.skills.is_empty() {
		role_preamble
	} else {
		let bodies = crate::loop_v1::skills::bodies(
			&crate::loop_v1::tools::workspace::workspace_root(),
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
				turn,
				max_turns,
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
	});

	let engine_max_turns = prepared.limits.max_turns.saturating_add(2);
	let hook = BudgetEnforcementHook::subagent(
		active_budget(),
		prepared.limits,
		Some(steer_shared.clone()),
		Some(on_step),
	)
	.with_active_tools(prepared.exposure_plan.active_tools());
	let tool_server = prepared.exposure_plan.build_server();
	let agent = build_agent_with_hook(
		env,
		&model_spec,
		&system_prompt,
		tool_server,
		engine_max_turns,
		prepared.role,
		hook,
	);

	let mut retry_attempt = 0u32;
	let mut res = loop {
		let prompt_fut = agent.prompt(effective_prompt.clone());
		let outcome = tokio::select! {
			biased;
			_ = prepared.cancel_rx.changed() => {
				break Err(WorkerFailure::Cancelled);
			}
			r = prompt_fut => r,
		};

		match outcome {
			Ok(resp) => {
				GLOBAL_RATE_PACER.note_success();
				break Ok(resp);
			}
			Err(err) => {
				let raw = err.to_string();
				let info = classify_llm_error(&raw);
				if info.kind == LlmErrorKind::RateLimited {
					GLOBAL_RATE_PACER.note_rate_limited();
				}
				let max_retries = info.kind.max_retries().min(4);
				if info.kind.is_retryable() && retry_attempt < max_retries {
					retry_attempt += 1;
					record_subagent_retry(task_id);
					let delay = compute_backoff_delay(&info, retry_attempt);
					let cancelled = tokio::select! {
						biased;
						_ = prepared.cancel_rx.changed() => true,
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
				r = follow_fut => r.map_err(|e| WorkerFailure::Failed(format!("subagent steering failed: {e}"))),
			};
			if let Ok(follow_output) = follow_res {
				res = Ok(follow_output);
			}
		}
	}

	let elapsed_ms = start.elapsed().as_millis() as u64;
	drop(permit);

	ACTIVE_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
	let mut output_res = res.map(|r| r.output());
	if let Ok(ref mut text) = output_res
		&& let Some(rec) = get_subagent_record(task_id)
		&& let Some(exhausted) = rec.budget_exhausted
	{
		text.push_str(&format!("\n\n[subagent note: {exhausted}]"));
	}

	let model_name = model_spec.as_str().to_string();
	(output_res.map(|text| (role, model_name, text)), elapsed_ms)
}
