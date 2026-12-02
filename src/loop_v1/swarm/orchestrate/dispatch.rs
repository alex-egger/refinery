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
mod tests {
	use std::sync::atomic::{AtomicUsize, Ordering};

	use rig::tool::Tool;
	use serde_json::json;

	use super::super::SwarmOrchestrate;
	use super::*;
	use crate::loop_v1::swarm::{
		config::swarm_config_snapshot,
		contract::{EvidenceKind, EvidenceReceipt},
		convoy::{
			ConvoyTaskSpec, create_convoy, list_convoys, state::set_test_store_mode,
			try_update_convoy_task,
		},
	};

	const CREATE_TITLE: &str = "dispatch-preflight-create-sentinel";
	const CONFIG_SENTINEL: &str = "dispatch-preflight-config-sentinel";

	#[test]
	fn schema_advertises_health_action() {
		let schema = SwarmOrchestrate.parameters();
		let actions = schema["properties"]["action"]["enum"]
			.as_array()
			.expect("action enum");
		assert!(actions.contains(&json!("health")));
		assert!(SwarmOrchestrate.description().contains("health"));
	}

	#[tokio::test]
	async fn memory_only_create_is_rejected_before_a_convoy_is_added() {
		set_test_store_mode(false);
		assert!(!list_convoys().iter().any(|c| c.title == CREATE_TITLE));

		let error = handle_swarm_orchestrate(args(json!({
			"action": "create",
			"title": CREATE_TITLE,
			"goal": "preflight regression",
			"dispatch": false,
			"tasks": [{"id": "t", "title": "Task", "prompt": "do it"}]
		})))
		.await
		.unwrap_err();
		assert!(error.contains("MEMORY-ONLY"), "{error}");
		assert!(
			!list_convoys().iter().any(|c| c.title == CREATE_TITLE),
			"create side effect escaped preflight"
		);
	}

	#[tokio::test]
	async fn memory_only_config_is_rejected_before_global_config_changes() {
		set_test_store_mode(false);
		let before = swarm_config_snapshot();
		assert!(
			!before
				.mayor_mcp_allowlist
				.iter()
				.any(|entry| entry == CONFIG_SENTINEL)
		);

		let error = handle_swarm_orchestrate(args(json!({
			"action": "config",
			"max_depth": 7,
			"mayor_mcp_allowlist": [CONFIG_SENTINEL]
		})))
		.await
		.unwrap_err();
		assert!(error.contains("MEMORY-ONLY"), "{error}");
		assert_eq!(
			swarm_config_snapshot(),
			before,
			"config side effect escaped preflight"
		);
	}

	#[tokio::test]
	async fn sticky_preflight_error_rejects_config_without_changing_it() {
		let before = swarm_config_snapshot();
		let sticky = sample_health(true, 2, Some("snapshot disk full"));

		let error = handle_with_health(
			args(json!({
				"action": "config",
				"mayor_mcp_allowlist": [CONFIG_SENTINEL]
			})),
			|| sticky.clone(),
		)
		.await
		.unwrap_err();
		assert!(error.contains("snapshot disk full"), "{error}");
		assert_eq!(
			swarm_config_snapshot(),
			before,
			"sticky error did not gate config"
		);
	}

	#[tokio::test]
	async fn non_json_output_uses_health_read_after_the_action() {
		let before = sample_health(true, 2, None);
		let after = sample_health(true, 9, None);
		let reads = AtomicUsize::new(0);

		let output = handle_with_health(args(json!({ "action": "formulas" })), || {
			if reads.fetch_add(1, Ordering::SeqCst) == 0 {
				before.clone()
			} else {
				after.clone()
			}
		})
		.await
		.expect("read-only formulas action");

		assert_eq!(
			reads.load(Ordering::SeqCst),
			2,
			"health must be read before and after"
		);
		assert!(output.ends_with(&after.line()), "{output}");
		assert!(!output.contains(&before.line()), "{output}");
	}

	#[tokio::test]
	async fn failure_recorded_during_action_is_surfaced_with_action_error() {
		let before = sample_health(true, 0, None);
		let after = sample_health(true, 1, Some("snapshot write rejected"));
		let reads = AtomicUsize::new(0);

		let error = handle_with_health(
			args(json!({
				"action": "show",
				"convoy_id": "dispatch-postflight-missing"
			})),
			|| {
				if reads.fetch_add(1, Ordering::SeqCst) == 0 {
					before.clone()
				} else {
					after.clone()
				}
			},
		)
		.await
		.unwrap_err();

		assert_eq!(reads.load(Ordering::SeqCst), 2);
		assert!(error.contains("unknown convoy"), "{error}");
		assert!(error.contains("snapshot write rejected"), "{error}");
	}

	#[tokio::test]
	async fn compact_show_excludes_detail_and_summary_only_false_restores_it() {
		set_test_store_mode(false);
		let spec = ConvoyTaskSpec {
			id: "t1".into(),
			title: "Compact task".into(),
			prompt: "SECRET_PROMPT_BODY".into(),
			role: None,
			depends_on: Vec::new(),
			touch_paths: Vec::new(),
			acceptance_filter: None,
			model: None,
			max_turns: None,
			contract: None,
			autonomy: None,
			tool_policy: None,
		};
		let convoy =
			create_convoy("Compact detail", "goal", vec![spec]).expect("convoy fixture");
		let _ = try_update_convoy_task(&convoy.id, "t1", |task| {
			task.artifact_summary = Some("SECRET_ARTIFACT_TRANSCRIPT\nmore".into());
			task.evidence.push(EvidenceReceipt::new(
				EvidenceKind::WorkerReport,
				&convoy.id,
				"t1",
				1,
				None,
				None,
				None,
				"SECRET_EVIDENCE_DETAIL_LOG",
			));
			task.refinery_retries = 7;
		});

		let compact = handle_action(args(json!({
			"action": "show",
			"convoy_id": convoy.id,
			"json_output": true
		})))
		.await
		.expect("compact show");
		assert!(compact.contains("\"prompt_chars\": 18"), "{compact}");
		assert!(compact.contains("\"evidence_count\": 1"), "{compact}");
		assert!(!compact.contains("SECRET_PROMPT_BODY"), "{compact}");
		assert!(!compact.contains("SECRET_EVIDENCE_DETAIL_LOG"), "{compact}");
		assert!(!compact.contains("\"detail\""), "{compact}");
		assert!(!compact.contains("refinery_retries"), "{compact}");
		let envelope: Value = serde_json::from_str(&compact).expect("compact JSON envelope");
		assert_eq!(envelope["view"], "compact");
		assert_eq!(envelope["convoy"]["tasks"][0]["prompt_chars"], 18);
		assert_eq!(
			envelope["convoy"]["tasks"][0]["artifact_summary"],
			"SECRET_ARTIFACT_TRANSCRIPT"
		);
		assert!(!compact.contains("refinery_retries"), "{compact}");
		let envelope: Value = serde_json::from_str(&compact).expect("compact JSON envelope");
		assert_eq!(envelope["view"], "compact");
		assert_eq!(
			envelope["convoy"]["tasks"][0]["evidence_last_kind"],
			"worker_report"
		);

		let full = handle_action(args(json!({
			"action": "show",
			"convoy_id": convoy.id,
			"json_output": true,
			"summary_only": false
		})))
		.await
		.expect("full show");
		assert!(full.contains("SECRET_PROMPT_BODY"), "{full}");
		assert!(full.contains("SECRET_EVIDENCE_DETAIL_LOG"), "{full}");
		assert!(full.contains("SECRET_ARTIFACT_TRANSCRIPT"), "{full}");
		assert!(full.contains("refinery_retries"), "{full}");
	}

	#[test]
	fn status_reports_dirty_host_fixture_and_does_not_claim_landing() {
		use std::fs;

		use crate::loop_v1::swarm::worktree::tests::init_temp_git_repo;

		let (repo_root, crate_dir) = init_temp_git_repo(None);
		let dirty_path = crate_dir.join("uncommitted_fixture.txt");
		fs::write(&dirty_path, "work in progress").expect("dirty fixture");

		let facts = read_host_git_facts(&crate_dir, &[]);
		let json_args = args(json!({ "action": "status", "json_output": true }));
		let output = render_status(&json_args, facts, &[], convoy_action_counts(&[]))
			.expect("status JSON");
		let value: Value = serde_json::from_str(&output).expect("valid status JSON");
		assert_eq!(value["view"], "compact");
		assert_eq!(value["host"]["dirty"], true);
		assert_eq!(value["host"]["landing_state"], "present_but_uncommitted");
		assert_eq!(value["host"]["clean_verified"], false);
		assert!(
			value["host"]["untracked_paths"]
				.as_array()
				.is_some_and(|paths| paths
					.iter()
					.any(|p| p.as_str() == Some("uncommitted_fixture.txt"))),
			"{output}"
		);
		assert!(
			value["recommended_next_action"]
				.as_str()
				.is_some_and(|next| next.contains("Commit or stash"))
		);

		let human_args = args(json!({ "action": "status" }));
		let human = render_status(
			&human_args,
			read_host_git_facts(&crate_dir, &[]),
			&[],
			convoy_action_counts(&[]),
		)
		.expect("status human");
		assert!(human.contains("dirty=true"), "{human}");
		assert!(
			human.contains("untracked: uncommitted_fixture.txt"),
			"{human}"
		);
		assert!(human.contains("Next: "), "{human}");

		fs::remove_file(&dirty_path).expect("clean fixture");
		let clean = render_status(
			&json_args,
			read_host_git_facts(&crate_dir, &[]),
			&[],
			convoy_action_counts(&[]),
		)
		.expect("clean status JSON");
		let clean_value: Value =
			serde_json::from_str(&clean).expect("valid clean status JSON");
		assert_eq!(
			clean_value["host"]["landing_state"],
			"clean_main_unverified"
		);
		assert_ne!(clean_value["host"]["landing_state"], "landed");
		let _ = fs::remove_dir_all(&repo_root);
	}
}
