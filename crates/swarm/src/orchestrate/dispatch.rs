//! Action dispatch, JSON entrypoint, and Mayor-only guards for `swarm_orchestrate`.
//!
//! Submodules:
//! - [`convoys`]: creating a Convoy, the built-in formulas, and the list/show views.
//! - [`escalations`]: listing escalations, and resolving one.
//! - [`worktrees`]: the managed-worktree list, and pruning.
//! - [`config`]: applying and rendering the global swarm config.
//! - [`scheduler`]: the Convoy scheduler control actions.

use serde_json::Value;
use std::path::Path;

use crate::{
	EvidenceKind,
	convoy::{Convoy, ConvoyTaskStatus, list_convoys, list_escalations},
	persistence,
	runtime::{dispatch_ready_wave, run_convoy_refinery},
	worktree::{head_commit_sha, list_managed_worktrees, resolve_repo_layout, run_git},
};
use refinery_base::Error;
use refinery_base::dotenv::Env;
use refinery_base::error::Context as _;
use refinery_tools::workspace::WORKSPACE_ROOT;

use super::{
	args::{SwarmOrchestrateArgs, required},
	render::{ConvoyActionCounts, HostGitFacts, render_status_human, status_view},
};

mod config;
mod convoys;
mod escalations;
mod scheduler;
mod worktrees;

/// Execute the same action payload accepted by the native tool (used by TUI slash commands).
///
/// Health is checked before dispatch (so a known-bad store cannot cause side effects) and again
/// after dispatch (so failures recorded by the action are surfaced). Non-JSON results carry the
/// status read after the action; JSON results keep their machine-readable shape.
pub fn execute_swarm_action_json(
	value: Value,
) -> refinery_base::BoxedFuture<'static, Result<String, Error>> {
	std::boxed::Box::pin(execute_swarm_action_json_chain(value))
}

async fn execute_swarm_action_json_chain(value: Value) -> Result<String, Error> {
	let args: SwarmOrchestrateArgs =
		serde_json::from_value(value).context("invalid swarm action")?;
	handle_swarm_orchestrate(args).await
}

/// Reject Mayor-only orchestration actions invoked from a delegated child task.
///
/// Root/Mayor calls have no task-local swarm context and retain their existing capabilities.
pub(super) fn guard_mayor_only_actions(action: &str, prune: bool) -> Result<(), Error> {
	if refinery_tools::workspace::current_task_context().is_none() {
		return Ok(());
	}
	let denial = match action {
		"config" => Some("global swarm config is Mayor-only"),
		"prune" => Some("worktree pruning is Mayor-only"),
		"worktrees" if prune => Some("worktree pruning is Mayor-only"),
		_ => None,
	};
	denial.map_or(Ok(()), |reason| Err(reason.into()))
}

pub(super) async fn handle_swarm_orchestrate(
	args: SwarmOrchestrateArgs,
) -> Result<String, Error> {
	handle_with_health(args, persistence::health).await
}

const MUTATING_ACTIONS: &[&str] = &[
	"create",
	"formula",
	"dispatch",
	"refinery",
	"resolve_escalation",
	"prune",
	"config",
];

const MEMORY_ONLY_ERROR: &str = "convoy state is MEMORY-ONLY (not durable); start the harness via AgentLoop::from_env before mutating or requesting JSON state.";

/// Health gate applied both before and after dispatch. Mutating and JSON requests require a
/// durable store; a sticky write error is fatal for every action. The health report is the
/// one exception: it runs everywhere, and a store that is not durable is exactly what it
/// reports, saying which parts need the repository and are skipped.
fn health_rejection(
	action: &str,
	health: &persistence::PersistenceHealth,
	json_output: bool,
	mutating: bool,
) -> Option<String> {
	if let Some(error) = &health.last_error {
		return Some(format!(
			"[convoy persistence failure: {error}] {}",
			health.line()
		));
	}
	if !health.durable && (json_output || mutating) && action != "health" {
		return Some(MEMORY_ONLY_ERROR.to_string());
	}
	None
}

fn with_action_error(result: &Result<String, Error>, error: String) -> String {
	match result {
		Err(action_error) => format!("{action_error}\n{error}"),
		Ok(_) => error,
	}
}

pub(super) async fn handle_with_health(
	args: SwarmOrchestrateArgs,
	read_health: impl Fn() -> persistence::PersistenceHealth,
) -> Result<String, Error> {
	let action = args.action.trim().to_ascii_lowercase();
	let json_output = args.json_output.unwrap_or(false);
	let scheduler_control = action == "scheduler"
		&& args.scheduler_action.as_deref().is_some_and(|operation| {
			["pause", "resume", "start"]
				.iter()
				.any(|candidate| operation.trim().eq_ignore_ascii_case(candidate))
		});
	let mutating = MUTATING_ACTIONS.contains(&action.as_str()) || scheduler_control;

	// Preflight: reject known-bad durability before `handle_action` can mutate anything.
	if let Some(error) = health_rejection(&action, &read_health(), json_output, mutating) {
		return Err(error.into());
	}

	let result = handle_action(args).await;

	// Postflight: legacy infallible writers may have recorded a failure during the action.
	let health = read_health();
	if let Some(error) = health_rejection(&action, &health, json_output, mutating) {
		return Err(Error::from(with_action_error(&result, error)));
	}
	if json_output {
		// Appending a status line would break machine-readable output.
		return result;
	}
	let status = health.line();
	match result {
		Ok(mut output) => {
			if !output.is_empty() {
				output.push('\n');
			}
			output.push_str(&status);
			Ok(output)
		}
		Err(error) => Err(format!("{error}\n{status}").into()),
	}
}

/// Read-only host facts for the integration snapshot. Failures are retained as `None` so the
/// renderer never claims a clean tree or `main` branch without evidence.
pub(super) fn read_host_git_facts(host_workspace: &Path, convoys: &[Convoy]) -> HostGitFacts {
	let Ok(layout) = resolve_repo_layout(host_workspace) else {
		return HostGitFacts::default();
	};
	let branch = run_git(&layout.git_root, &["rev-parse", "--abbrev-ref", "HEAD"])
		.ok()
		.filter(|s| !s.is_empty());
	let head_sha = head_commit_sha(&layout.git_root).ok();
	let porcelain = run_git(
		&layout.git_root,
		&["status", "--porcelain", "--untracked-files=all"],
	)
	.ok();
	let landed_shas = landed_evidence_shas(convoys);
	let landed_verified = head_sha
		.as_deref()
		.is_some_and(|head| verify_landed_ancestry(&layout.git_root, head, &landed_shas));
	HostGitFacts {
		branch,
		head_sha,
		porcelain,
		landed_verified,
	}
}

fn landed_evidence_shas(convoys: &[Convoy]) -> Vec<String> {
	let mut shas = Vec::new();
	for convoy in convoys {
		for task in &convoy.tasks {
			for receipt in &task.evidence {
				if receipt.kind == EvidenceKind::Landed
					&& let Some(sha) = receipt.commit_sha.as_deref()
					&& sha.len() >= 12
					&& !shas.iter().any(|existing| existing == sha)
					&& shas.len() < 8
				{
					shas.push(sha.to_string());
				}
			}
		}
	}
	shas
}

fn verify_landed_ancestry(git_root: &Path, head: &str, landed_shas: &[String]) -> bool {
	landed_shas.iter().any(|sha| {
		head == sha
			|| head.starts_with(sha.as_str())
			|| run_git(git_root, &["merge-base", "--is-ancestor", sha, "HEAD"]).is_ok()
	})
}

pub(super) fn convoy_action_counts(convoys: &[Convoy]) -> ConvoyActionCounts {
	let mut counts = ConvoyActionCounts {
		ready_for_refinery: 0,
		running: 0,
		escalated: 0,
		unresolved_escalations: list_escalations(true).len(),
	};
	for convoy in convoys {
		for task in &convoy.tasks {
			match task.status {
				ConvoyTaskStatus::ReadyForRefinery => counts.ready_for_refinery += 1,
				ConvoyTaskStatus::Running => counts.running += 1,
				ConvoyTaskStatus::Escalated => counts.escalated += 1,
				_ => {}
			}
		}
	}
	counts
}

pub(super) fn render_status(
	args: &SwarmOrchestrateArgs,
	facts: HostGitFacts,
	worktrees: &[crate::worktree::ManagedWorktreeInfo],
	convoy: ConvoyActionCounts,
) -> Result<String, Error> {
	let view = status_view(&facts, worktrees, convoy, args.summary_only.unwrap_or(true));
	if args.json_output.unwrap_or(false) {
		serde_json::to_string_pretty(&view)
			.map_err(|e| e.to_string())
			.map_err(Error::from)
	} else {
		Ok(render_status_human(&view))
	}
}

/// Whether the caller asked for machine-readable output.
fn wants_json(args: &SwarmOrchestrateArgs) -> bool {
	args.json_output.unwrap_or(false)
}

/// Whether the caller wants the compact rendering, which is the default.
fn wants_compact(args: &SwarmOrchestrateArgs) -> bool {
	args.summary_only.unwrap_or(true)
}

pub(super) async fn handle_action(args: SwarmOrchestrateArgs) -> Result<String, Error> {
	let action = args.action.trim().to_ascii_lowercase();
	guard_mayor_only_actions(&action, args.prune.unwrap_or(false))?;
	if action == "scheduler" {
		return self::scheduler::handle_scheduler(&args).await;
	}
	match action.as_str() {
		"create" | "formula" => convoys::create(&args).await,
		"formulas" => convoys::formulas(),
		"health" => {
			if wants_json(&args) {
				serde_json::to_string_pretty(&persistence::health())
					.map_err(|e| e.to_string())
					.map_err(Error::from)
			} else {
				// The dispatcher appends the status it read after the action.
				Ok(String::new())
			}
		}
		"list" => convoys::list(&args),
		"show" => convoys::show(&args),
		"dispatch" => {
			let id = required(args.convoy_id.as_deref(), "convoy_id")?;
			let env = Env::new().context("env error")?;
			dispatch_ready_wave(&env, id).await
		}
		"refinery" => {
			let id = required(args.convoy_id.as_deref(), "convoy_id")?;
			let env = Env::new().context("env error")?;
			let outcome = run_convoy_refinery(&env, id, args.prune.unwrap_or(true)).await?;
			let mut output = outcome.summary.clone();
			for (branch, diagnostics) in outcome.failed_branches {
				output.push_str(&format!("\n\n✗ {branch}:\n{diagnostics}"));
			}
			Ok(output)
		}
		"escalations" => escalations::list(&args),
		"resolve_escalation" => escalations::resolve(&args).await,
		"worktrees" => worktrees::list(&args),
		"prune" => worktrees::prune(&args),
		"config" => config::apply(&args),
		"status" => {
			let convoys = list_convoys();
			let worktrees = list_managed_worktrees(&WORKSPACE_ROOT)?;
			let facts = read_host_git_facts(&WORKSPACE_ROOT, &convoys);
			let convoy = convoy_action_counts(&convoys);
			render_status(&args, facts, &worktrees, convoy)
		}
		_ => Err(format!("unknown swarm action `{}`", args.action).into()),
	}
}
#[cfg(test)]
pub(super) fn args(value: Value) -> SwarmOrchestrateArgs {
	serde_json::from_value(value).expect("valid swarm orchestrate args")
}

#[cfg(test)]
pub(super) fn sample_health(
	durable: bool,
	writes: u64,
	last_error: Option<&str>,
) -> persistence::PersistenceHealth {
	persistence::PersistenceHealth {
		durable,
		path: durable.then(|| "/tmp/convoys.json".to_string()),
		version: 1,
		writes,
		failures: u64::from(last_error.is_some()),
		last_error: last_error.map(str::to_string),
		note: (!durable).then(|| "convoy state is memory-only".to_string()),
	}
}

#[cfg(test)]
mod tests;
