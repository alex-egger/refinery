//! Action dispatch, JSON entrypoint, and Mayor-only guards for `swarm_orchestrate`.

mod scheduler;

use serde_json::Value;
use std::path::Path;

use crate::loop_v1::{
	dotenv::Env,
	swarm::{
		EvidenceKind, OrchestratorMode,
		convoy::{
			Convoy, ConvoyTaskStatus, get_convoy, list_convoys, list_escalations,
			resolve_escalation,
		},
		formulas::BUILTIN_FORMULAS,
		persistence,
		runtime::{dispatch_ready_wave, run_convoy_refinery},
		update_swarm_config,
		worktree::{
			head_commit_sha, list_managed_worktrees, prune_managed_worktrees,
			resolve_repo_layout, run_git,
		},
	},
	tools::workspace::WORKSPACE_ROOT,
};

use super::{
	args::{SwarmOrchestrateArgs, required},
	render::{
		COMPACT_CONVOY_LIMIT, ConvoyActionCounts, HostGitFacts, compact_convoy_list,
		compact_convoy_show, compact_worktrees, render_compact_convoy_list,
		render_compact_convoy_show, render_compact_worktrees, render_convoy,
		render_status_human, status_view,
	},
};

/// Execute the same action payload accepted by the native tool (used by TUI slash commands).
///
/// Health is checked before dispatch (so a known-bad store cannot cause side effects) and again
/// after dispatch (so failures recorded by the action are surfaced). Non-JSON results carry the
/// status read after the action; JSON results keep their machine-readable shape.
pub(crate) async fn execute_swarm_action_json(value: Value) -> Result<String, String> {
	let args: SwarmOrchestrateArgs =
		serde_json::from_value(value).map_err(|e| format!("invalid swarm action: {e}"))?;
	handle_swarm_orchestrate(args).await
}

/// Reject Mayor-only orchestration actions invoked from a delegated child task.
///
/// Root/Mayor calls have no task-local swarm context and retain their existing capabilities.
pub(super) fn guard_mayor_only_actions(action: &str, prune: bool) -> Result<(), String> {
	if crate::loop_v1::tools::workspace::current_task_context().is_none() {
		return Ok(());
	}
	let denial = match action {
		"config" => Some("global swarm config is Mayor-only"),
		"prune" => Some("worktree pruning is Mayor-only"),
		"worktrees" if prune => Some("worktree pruning is Mayor-only"),
		_ => None,
	};
	denial.map_or(Ok(()), |reason| Err(reason.to_string()))
}

pub(super) async fn handle_swarm_orchestrate(
	args: SwarmOrchestrateArgs,
) -> Result<String, String> {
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
/// durable store; a sticky write error is fatal for every action.
fn health_rejection(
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
	if !health.durable && (json_output || mutating) {
		return Some(MEMORY_ONLY_ERROR.to_string());
	}
	None
}

fn with_action_error(result: &Result<String, String>, error: String) -> String {
	match result {
		Err(action_error) => format!("{action_error}\n{error}"),
		Ok(_) => error,
	}
}

pub(super) async fn handle_with_health(
	args: SwarmOrchestrateArgs,
	read_health: impl Fn() -> persistence::PersistenceHealth,
) -> Result<String, String> {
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
	if let Some(error) = health_rejection(&read_health(), json_output, mutating) {
		return Err(error);
	}

	let result = handle_action(args).await;

	// Postflight: legacy infallible writers may have recorded a failure during the action.
	let health = read_health();
	if let Some(error) = health_rejection(&health, json_output, mutating) {
		return Err(with_action_error(&result, error));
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
		Err(error) => Err(format!("{error}\n{status}")),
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
	worktrees: &[crate::loop_v1::swarm::worktree::ManagedWorktreeInfo],
	convoy: ConvoyActionCounts,
) -> Result<String, String> {
	let view = status_view(&facts, worktrees, convoy, args.summary_only.unwrap_or(true));
	if args.json_output.unwrap_or(false) {
		serde_json::to_string_pretty(&view).map_err(|e| e.to_string())
	} else {
		Ok(render_status_human(&view))
	}
}

#[derive(serde::Serialize)]
struct CompactConfigView {
	mode: &'static str,
	max_depth: usize,
	auto_worktree: bool,
	auto_refinery: bool,
	max_refinery_retries: u32,
	witness_enabled: bool,
}

pub(super) async fn handle_action(args: SwarmOrchestrateArgs) -> Result<String, String> {
	let action = args.action.trim().to_ascii_lowercase();
	let compact = args.summary_only.unwrap_or(true);
	guard_mayor_only_actions(&action, args.prune.unwrap_or(false))?;
	if action == "scheduler" {
		return self::scheduler::handle_scheduler(&args).await;
	}
	match action.as_str() {
		"create" | "formula" => super::super::orchestrate_args::run(&args).await,
		"formulas" => Ok(BUILTIN_FORMULAS
			.iter()
			.map(|f| format!("{} — {}", f.name, f.summary))
			.collect::<Vec<_>>()
			.join("\n")),
		"health" => {
			if args.json_output.unwrap_or(false) {
				serde_json::to_string_pretty(&persistence::health()).map_err(|e| e.to_string())
			} else {
				// The dispatcher appends the status it read after the action.
				Ok(String::new())
			}
		}
		"list" => {
			let convoys = list_convoys();
			if args.json_output.unwrap_or(false) {
				let payload = if compact {
					serde_json::to_string_pretty(&compact_convoy_list(
						&convoys,
						COMPACT_CONVOY_LIMIT,
					))
				} else {
					serde_json::to_string_pretty(&convoys)
				};
				return payload.map_err(|e| e.to_string());
			}
			if convoys.is_empty() {
				return Ok("No Convoys. Use action=create or action=formula.".to_string());
			}
			if compact {
				return Ok(render_compact_convoy_list(&convoys));
			}
			Ok(convoys
				.iter()
				.map(|c| {
					let statuses = c
						.tasks
						.iter()
						.map(|t| format!("{}:{}", t.id, t.status.as_str()))
						.collect::<Vec<_>>()
						.join(", ");
					format!("{} — {} [{}]", c.id, c.title, statuses)
				})
				.collect::<Vec<_>>()
				.join("\n"))
		}
		"show" => {
			let id = required(args.convoy_id.as_deref(), "convoy_id")?;
			let convoy = get_convoy(id).ok_or_else(|| format!("unknown convoy `{id}`"))?;
			if args.json_output.unwrap_or(false) {
				let payload = if compact {
					serde_json::to_string_pretty(&compact_convoy_show(&convoy))
				} else {
					serde_json::to_string_pretty(&convoy)
				};
				return payload.map_err(|e| e.to_string());
			}
			if compact {
				return Ok(render_compact_convoy_show(&convoy));
			}
			Ok(render_convoy(&convoy))
		}
		"dispatch" => {
			let id = required(args.convoy_id.as_deref(), "convoy_id")?;
			let env = Env::new().map_err(|e| format!("env error: {e}"))?;
			dispatch_ready_wave(&env, id)
		}
		"refinery" => {
			let id = required(args.convoy_id.as_deref(), "convoy_id")?;
			let env = Env::new().map_err(|e| format!("env error: {e}"))?;
			let outcome = run_convoy_refinery(&env, id, args.prune.unwrap_or(true)).await?;
			let mut output = outcome.summary.clone();
			for (branch, diagnostics) in outcome.failed_branches {
				output.push_str(&format!("\n\n✗ {branch}:\n{diagnostics}"));
			}
			Ok(output)
		}
		"escalations" => {
			let records = list_escalations(args.unresolved_only.unwrap_or(true));
			if args.json_output.unwrap_or(false) {
				return serde_json::to_string_pretty(&records).map_err(|e| e.to_string());
			}
			if records.is_empty() {
				return Ok("No matching escalations.".to_string());
			}
			Ok(records
				.iter()
				.map(|e| {
					format!(
						"#{} {}{}\n  {}\n  Options: {}",
						e.id,
						e.summary,
						e.resolution
							.as_ref()
							.map(|r| format!(" [resolved: {r}]"))
							.unwrap_or_default(),
						e.details.lines().next().unwrap_or_default(),
						e.options.join(" | ")
					)
				})
				.collect::<Vec<_>>()
				.join("\n\n"))
		}
		"resolve_escalation" => {
			let id = args
				.escalation_id
				.ok_or_else(|| "`escalation_id` is required".to_string())?;
			let resolution = required(args.resolution.as_deref(), "resolution")?;
			let requeue = args.requeue.unwrap_or(false);
			let record = resolve_escalation(id, resolution, requeue)?;
			let mut output = format!("Resolved escalation #{id}.");
			if requeue && let Some(convoy_id) = record.convoy_id {
				let env = Env::new().map_err(|e| format!("env error: {e}"))?;
				output.push('\n');
				output.push_str(&dispatch_ready_wave(&env, &convoy_id)?);
			}
			Ok(output)
		}
		"worktrees" => {
			let worktrees = list_managed_worktrees(&WORKSPACE_ROOT)?;
			if args.json_output.unwrap_or(false) {
				let payload = if compact {
					serde_json::to_string_pretty(&compact_worktrees(&worktrees))
				} else {
					serde_json::to_string_pretty(&worktrees)
				};
				return payload.map_err(|e| e.to_string());
			}
			if worktrees.is_empty() && !compact {
				return Ok("No managed `.loop-worktrees` worktrees.".to_string());
			}
			if compact {
				return Ok(render_compact_worktrees(&worktrees));
			}
			Ok(worktrees
				.iter()
				.map(|wt| {
					format!(
						"{}  {}  {}{}{}",
						wt.branch,
						wt.head_sha,
						wt.path.display(),
						if wt.dirty { "  [dirty]" } else { "" },
						if wt.is_refinery { "  [refinery]" } else { "" }
					)
				})
				.collect::<Vec<_>>()
				.join("\n"))
		}
		"prune" => {
			let removed =
				prune_managed_worktrees(&WORKSPACE_ROOT, args.force.unwrap_or(false))?;
			Ok(format!(
				"Pruned {removed} managed worktree(s). Unmerged clean branches and dirty worktrees are preserved unless force=true."
			))
		}
		"config" => {
			let requested_mode = args
				.mode
				.as_deref()
				.map(|raw| {
					OrchestratorMode::parse(raw)
						.ok_or_else(|| format!("unknown orchestrator mode `{raw}`"))
				})
				.transpose()?;
			let config = update_swarm_config(|config| {
				if let Some(mode) = requested_mode {
					config.mode = mode;
				}
				if let Some(value) = args.max_depth {
					config.max_depth = value;
				}
				if let Some(value) = args.auto_worktree {
					config.auto_worktree = value;
				}
				if let Some(value) = args.auto_refinery {
					config.auto_refinery = value;
				}
				if let Some(value) = args.max_refinery_retries {
					config.max_refinery_retries = value;
				}
				if let Some(value) = args.witness_enabled {
					config.witness_enabled = value;
				}
				if let Some(value) = args.mayor_mcp_allowlist {
					config.mayor_mcp_allowlist = value;
				}
				if let Some(value) = args.worker_mcp_ceiling {
					config.worker_mcp_ceiling = value;
				}
			});
			if compact {
				let view = CompactConfigView {
					mode: config.mode.as_str(),
					max_depth: config.max_depth,
					auto_worktree: config.auto_worktree,
					auto_refinery: config.auto_refinery,
					max_refinery_retries: config.max_refinery_retries,
					witness_enabled: config.witness_enabled,
				};
				serde_json::to_string_pretty(&view).map_err(|e| e.to_string())
			} else {
				serde_json::to_string_pretty(&config).map_err(|e| e.to_string())
			}
		}
		"status" => {
			let convoys = list_convoys();
			let worktrees = list_managed_worktrees(&WORKSPACE_ROOT)?;
			let facts = read_host_git_facts(&WORKSPACE_ROOT, &convoys);
			let convoy = convoy_action_counts(&convoys);
			render_status(&args, facts, &worktrees, convoy)
		}

		_ => Err(format!("unknown swarm action `{}`", args.action)),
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
	}
}

#[cfg(test)]
mod tests;
