//! Top-level Refinery batch orchestration: journaling, recovery, guards, verification, acceptance,
//! and host landing.

use std::{path::Path, sync::LazyLock};

use tokio::sync::Mutex;

use crate::{
	refinery_guards,
	worktree::{head_commit_sha, resolve_repo_layout},
};

use super::{
	host::{
		FastForwardResult, fast_forward_host, prune_merged_worktrees, rejection_summary,
		success_summary,
	},
	integration::integrate_and_bisect,
	journal::{JournalEntry, JournalPhase},
	recovery::{RecoveryInput, maybe_recover, reset_stale_journal_tip},
	types::{RefineryCandidate, RefineryOutcome, VerifyFn},
	verifier::default_cargo_verifier,
};
use crate::refinery::journal;
use refinery_base::Error;

static REFINERY_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

/// Run the Refinery merge queue on `candidates` against `host_workspace`.
pub async fn run_refinery_batch(
	host_workspace: &Path,
	candidates: &[RefineryCandidate],
	prune_merged: bool,
) -> Result<RefineryOutcome, Error> {
	run_refinery_with_verifier(
		host_workspace,
		candidates,
		prune_merged,
		&default_cargo_verifier,
	)
	.await
}

pub(crate) async fn run_refinery_with_verifier(
	host_workspace: &Path,
	candidates: &[RefineryCandidate],
	prune_merged: bool,
	verifier: &VerifyFn,
) -> Result<RefineryOutcome, Error> {
	// Serialize tasks in this process; the OS lock below also excludes other processes.
	let _guard = REFINERY_LOCK.lock().await;
	let layout = match resolve_repo_layout(host_workspace) {
		Ok(layout) => layout,
		Err(_) if candidates.is_empty() => {
			return Ok(empty_outcome());
		}
		Err(err) => return Err(err),
	};
	let _file_lock = journal::acquire_refinery_lock(&layout)?;
	let journal_path = journal::journal_path(&layout);
	let prior = journal::load_journal(&journal_path)?;
	let initial_head = head_commit_sha(&layout.git_root)?;
	let tip = refinery_guards::refinery_tip(&layout)?;

	// Recovery only ever happens on an explicit call. A corrupt journal fails closed above,
	// before any worktree, ref, or host mutation.
	if let Some(entry) = &prior
		&& let Some(outcome) = maybe_recover(RecoveryInput {
			host_workspace,
			layout: &layout,
			journal_path: &journal_path,
			entry,
			host_head: &initial_head,
			tip: tip.as_deref(),
			candidates,
			verifier,
			prune_merged,
		})
		.await?
	{
		return Ok(outcome);
	}

	if candidates.is_empty() {
		return Ok(empty_outcome());
	}

	// Fail closed before creating/resetting a worktree or touching any ref. A dirty host must
	// never be autostashed, reset, or fast-forwarded out from under the user.
	refinery_guards::ensure_host_tree_clean(&layout)?;

	// A journalled but stale tip is preserved in a durable backup ref before any reset. Unknown
	// unlanded tips (no valid journal) keep the legacy fail-closed refusal.
	let backup_ref = if let Some(entry) = &prior {
		reset_stale_journal_tip(&layout, entry, &initial_head)?
	} else {
		refinery_guards::ensure_refinery_branch_is_landable(&layout, &initial_head)?;
		None
	};

	// Integrating is recorded before `prepare_refinery_worktree` or any ref mutation.
	let mut entry =
		JournalEntry::integrating(initial_head.clone(), candidates.to_vec(), backup_ref);
	journal::write_journal(&journal_path, &entry)?;

	let mut refinery_crate_root = None;
	let (verified_sha, landed_candidates, mut failed_branches) = integrate_and_bisect(
		&layout,
		&initial_head,
		candidates,
		verifier,
		&mut refinery_crate_root,
	)
	.await?;
	let refinery_crate_root = refinery_crate_root.ok_or_else(|| {
		"Refinery worktree was not prepared; refusing to run acceptance filters on the host"
			.to_string()
	})?;
	refinery_guards::ensure_refinery_crate_root(&layout, &refinery_crate_root)?;

	// Verified is recorded after the full-suite integration passes, before acceptance filters.
	entry = entry.with_phase(JournalPhase::Verified);
	entry.verified_sha = Some(verified_sha.clone());
	entry.verified_candidates = landed_candidates.clone();
	entry.diagnostics = failed_branches.clone();
	journal::write_journal(&journal_path, &entry)?;

	if let Some(outcome) = refinery_guards::acceptance_gate(
		&landed_candidates,
		&refinery_crate_root,
		verifier,
		&mut failed_branches,
		verified_sha.clone(),
	)
	.await
	{
		entry = entry.with_phase(JournalPhase::Rejected);
		entry.diagnostics = failed_branches.clone();
		entry.outcome = Some(outcome.clone());
		journal::write_journal(&journal_path, &entry)?;
		return Ok(outcome);
	}

	if landed_candidates.is_empty() || verified_sha == initial_head {
		let outcome = RefineryOutcome {
			merged_branches: Vec::new(),
			merged_commit: None,
			failed_branches: failed_branches.clone(),
			fast_forwarded_host: false,
			summary: rejection_summary(&failed_branches, &initial_head),
		};
		entry = entry.with_phase(JournalPhase::Rejected);
		entry.diagnostics = failed_branches;
		entry.outcome = Some(outcome.clone());
		journal::write_journal(&journal_path, &entry)?;
		return Ok(outcome);
	}

	let merged_branches: Vec<String> =
		landed_candidates.iter().map(|c| c.branch.clone()).collect();
	let FastForwardResult {
		fast_forwarded: fast_forwarded_host,
		skip_reason,
	} = fast_forward_host(&layout, &initial_head, &verified_sha)?;

	if !fast_forwarded_host {
		// Remain Verified so a later explicit call can retry acceptance + fast-forward from the
		// journaled verified SHA without re-running the full suite.
		entry.diagnostics = failed_branches.clone();
		journal::write_journal(&journal_path, &entry)?;
		let summary = success_summary(
			&merged_branches,
			&verified_sha,
			false,
			skip_reason.as_deref(),
			&[],
			&[],
		);
		return Ok(RefineryOutcome {
			merged_branches,
			merged_commit: Some(verified_sha),
			failed_branches,
			fast_forwarded_host: false,
			summary,
		});
	}

	let prune_failures = if prune_merged {
		prune_merged_worktrees(host_workspace, &landed_candidates)
	} else {
		Vec::new()
	};
	let summary = success_summary(
		&merged_branches,
		&verified_sha,
		true,
		None,
		&failed_branches,
		&prune_failures,
	);
	let outcome = RefineryOutcome {
		merged_branches,
		merged_commit: Some(verified_sha),
		failed_branches: failed_branches.clone(),
		fast_forwarded_host,
		summary,
	};

	// Landed is written only after the host fast-forward and prune attempt have completed.
	entry = entry.with_phase(JournalPhase::Landed);
	entry.diagnostics = failed_branches;
	entry.outcome = Some(outcome.clone());
	journal::write_journal(&journal_path, &entry)?;
	Ok(outcome)
}

fn empty_outcome() -> RefineryOutcome {
	let empty = empty_branch_notes();
	let summary = if empty.is_empty() {
		"Refinery queue is empty — nothing to merge.".to_string()
	} else {
		format!(
			"No candidate branch held a commit over its base, so there is nothing to merge: {}.",
			empty.join("; ")
		)
	};
	RefineryOutcome {
		merged_branches: Vec::new(),
		merged_commit: None,
		failed_branches: Vec::new(),
		fast_forwarded_host: false,
		summary,
	}
}

/// The finished workers whose branch the harness measured as holding no commit over its base.
///
/// A research task may rightly end with no change, so the queue saying nothing to merge names
/// the branches that held no commit instead of presenting their workers as never having run.
fn empty_branch_notes() -> Vec<String> {
	crate::delegate::list_subagent_records()
		.into_iter()
		.filter_map(|record| {
			let base: String = record.empty_branch.as_deref()?.chars().take(12).collect();
			let branch = record
				.branch
				.clone()
				.unwrap_or_else(|| format!("task-{}", record.id));
			Some(format!("`{branch}` (no commit over `{base}`)"))
		})
		.collect()
}
