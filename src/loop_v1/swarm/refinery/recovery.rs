//! Deterministic recovery from the versioned Refinery journal on an explicit subsequent run.
//!
//! Recovery never runs at startup. Outcomes are replayed only when the current candidate batch is
//! empty or has full identity equality (label, branch, worktree, acceptance filter) with the
//! journalled batch; a different Convoy backs up/resets its stale tip and integrates fresh.
//! A journalled `Landed` batch or a verified commit already contained in host HEAD is replayed
//! idempotently, a `Verified` tip with a matching SHA resumes acceptance + host fast-forward with
//! the *journaled* candidates, a `Rejected` batch returns its preserved outcome without
//! re-verifying, and an interrupted `Integrating` (or stale rejected) tip is only reset after a
//! durable backup ref is created and host/Refinery state is validated clean.

use std::path::Path;

use crate::loop_v1::swarm::{
	refinery_guards,
	worktree::{RepoLayout, prepare_refinery_worktree, run_git},
};

use super::{
	host::{
		FastForwardResult, fast_forward_host, prune_merged_worktrees, rejection_summary,
		success_summary,
	},
	journal::{JournalEntry, JournalPhase, write_journal},
	types::{RefineryCandidate, RefineryOutcome, VerifyFn},
};

pub(super) struct RecoveryInput<'a> {
	pub host_workspace: &'a Path,
	pub layout: &'a RepoLayout,
	pub journal_path: &'a Path,
	pub entry: &'a JournalEntry,
	pub host_head: &'a str,
	pub tip: Option<&'a str>,
	pub candidates: &'a [RefineryCandidate],
	pub verifier: &'a VerifyFn,
	pub prune_merged: bool,
}

pub(super) async fn maybe_recover(
	input: RecoveryInput<'_>,
) -> Result<Option<RefineryOutcome>, String> {
	let RecoveryInput {
		host_workspace,
		layout,
		journal_path,
		entry,
		host_head,
		tip,
		candidates,
		verifier,
		prune_merged,
	} = input;
	refinery_guards::ensure_host_tree_clean(layout).map_err(|e| e.to_string())?;

	// Highest priority: the verified commit is already contained in host HEAD (e.g. a crash
	// after the fast-forward but before the Landed write, or a later host commit). Replay only
	// for the same batch; a different Convoy must reset the stale tip and integrate fresh.
	let verified_sha = entry.verified_sha.as_deref();
	let already_landed_sha = verified_sha
		.filter(|sha| *sha != entry.base_sha && is_ancestor(&layout.git_root, sha, host_head));
	if replay_allowed(candidates, &entry.candidates)
		&& !entry.verified_candidates.is_empty()
		&& let Some(sha) = already_landed_sha
	{
		let outcome = entry
			.outcome
			.clone()
			.unwrap_or_else(|| recovered_landed_outcome(entry, sha));
		let mut landed = entry.clone().with_phase(JournalPhase::Landed);
		landed.outcome = Some(outcome.clone());
		write_journal(journal_path, &landed)?;
		return Ok(Some(outcome));
	}

	match entry.phase {
		JournalPhase::Landed => {
			if !replay_allowed(candidates, &entry.candidates) {
				return Ok(None);
			}

			let sha = verified_sha
				.ok_or_else(|| "journalled landed batch has no SHA".to_string())?;
			if !is_ancestor(&layout.git_root, sha, host_head) {
				return Err(format!(
					"Refinery journal says batch landed at `{sha}`, but host HEAD `{host_head}` no longer contains it; refusing to mutate branches"
				));
			}
			Ok(Some(entry.outcome.clone().ok_or_else(|| {
				"journalled landed batch has no outcome".to_string()
			})?))
		}
		JournalPhase::Rejected => {
			let expected = verified_sha.unwrap_or(&entry.base_sha);
			let tip_preserved = tip.is_none()
				|| tip == Some(expected)
				|| tip.is_some_and(|t| is_ancestor(&layout.git_root, t, host_head));
			if tip_preserved && replay_allowed(candidates, &entry.candidates) {
				return Ok(Some(entry.outcome.clone().ok_or_else(|| {
					"journalled rejected batch has no outcome".to_string()
				})?));
			}
			// A different candidate set or a moved tip is stale: fall through to backup + reset.
			Ok(None)
		}
		JournalPhase::Verified => {
			if !replay_allowed(candidates, &entry.candidates) {
				return Ok(None);
			}

			let sha = verified_sha
				.ok_or_else(|| "journalled verified batch has no SHA".to_string())?;
			if tip != Some(sha) {
				return Ok(None);
			}
			resume_verified(
				host_workspace,
				layout,
				journal_path,
				entry,
				sha,
				verifier,
				prune_merged,
			)
			.await
			.map(Some)
		}
		JournalPhase::Integrating => {
			// Integration itself is not resumable: worktree/ref mutations may be half-done.
			Ok(None)
		}
	}
}

/// Resume a fully verified batch: acceptance filters, guarded host fast-forward, prune, Landed.
async fn resume_verified(
	host_workspace: &Path,
	layout: &RepoLayout,
	journal_path: &Path,
	entry: &JournalEntry,
	verified_sha: &str,
	verifier: &VerifyFn,
	prune_merged: bool,
) -> Result<RefineryOutcome, String> {
	// A verified journal can legitimately end with no landing candidates (e.g. every merge
	// conflicted) or with the verified SHA still at the base. Treat it like a fresh no-op batch:
	// persist a rejection outcome so later calls do not get stuck on an unrecoverable error.
	if entry.verified_candidates.is_empty() || verified_sha == entry.base_sha {
		let failed_branches = entry.diagnostics.clone();
		let outcome = RefineryOutcome {
			merged_branches: Vec::new(),
			merged_commit: None,
			failed_branches: failed_branches.clone(),
			fast_forwarded_host: false,
			summary: rejection_summary(&failed_branches, &entry.base_sha),
		};
		let mut rejected = entry.clone().with_phase(JournalPhase::Rejected);
		rejected.diagnostics = failed_branches;
		rejected.outcome = Some(outcome.clone());
		write_journal(journal_path, &rejected)?;
		return Ok(outcome);
	}

	// The tip already matches the verified SHA; this validates/refreshes the clean dedicated
	// worktree and never resets it away from a different commit.
	let (_refinery_git_root, crate_root) = prepare_refinery_worktree(layout, verified_sha)?;
	refinery_guards::ensure_refinery_crate_root(layout, &crate_root)?;

	let landed = &entry.verified_candidates;
	let mut diagnostics = entry.diagnostics.clone();
	if let Some(outcome) = refinery_guards::acceptance_gate(
		landed,
		&crate_root,
		verifier,
		&mut diagnostics,
		verified_sha.to_string(),
	)
	.await
	{
		let mut rejected = entry.clone().with_phase(JournalPhase::Rejected);
		rejected.diagnostics = diagnostics;
		rejected.outcome = Some(outcome.clone());
		write_journal(journal_path, &rejected)?;
		return Ok(outcome);
	}

	let merged_branches: Vec<String> = landed.iter().map(|c| c.branch.clone()).collect();
	let FastForwardResult {
		fast_forwarded,
		skip_reason,
	} = fast_forward_host(layout, &entry.base_sha, verified_sha)?;

	if !fast_forwarded {
		// Stay in Verified: a later explicit call can resume the fast-forward again.
		let mut pending = entry.clone();
		pending.diagnostics = diagnostics.clone();
		write_journal(journal_path, &pending)?;
		let summary = success_summary(
			&merged_branches,
			verified_sha,
			false,
			skip_reason.as_deref(),
			&[],
			&[],
		);
		return Ok(RefineryOutcome {
			merged_branches,
			merged_commit: Some(verified_sha.to_string()),
			failed_branches: diagnostics,
			fast_forwarded_host: false,
			summary,
		});
	}

	let prune_failures = if prune_merged {
		prune_merged_worktrees(host_workspace, landed)
	} else {
		Vec::new()
	};
	let summary = success_summary(
		&merged_branches,
		verified_sha,
		true,
		None,
		&diagnostics,
		&prune_failures,
	);
	let outcome = RefineryOutcome {
		merged_branches,
		merged_commit: Some(verified_sha.to_string()),
		failed_branches: diagnostics.clone(),
		fast_forwarded_host: true,
		summary: format!("{summary} (resumed from journal)"),
	};
	let mut landed_entry = entry.clone().with_phase(JournalPhase::Landed);
	landed_entry.diagnostics = diagnostics;
	landed_entry.outcome = Some(outcome.clone());
	write_journal(journal_path, &landed_entry)?;
	Ok(outcome)
}

/// Back up and reset a stale tip from an interrupted or superseded journalled batch.
///
/// Nothing is reset when there is no Refinery branch or it already points at host HEAD. A
/// journalled tip fully contained in host HEAD is archived even when the journal base is older,
/// because the journalled work has already landed; other tips still require the strict base match.
pub(super) fn reset_stale_journal_tip(
	layout: &RepoLayout,
	entry: &JournalEntry,
	host_head: &str,
) -> Result<Option<String>, String> {
	let Some(tip) = refinery_guards::refinery_tip(layout)? else {
		return Ok(None);
	};
	if tip == host_head {
		return Ok(None);
	}
	// An already-landed tip can safely be archived and moved forward to the current HEAD; any
	// other divergence from the journal base stays fail closed.
	let landed_tip = entry.verified_sha.as_deref().is_some_and(|sha| {
		sha != entry.base_sha
			&& is_ancestor(&layout.git_root, sha, host_head)
			&& is_ancestor(&layout.git_root, &tip, host_head)
	});
	if host_head != entry.base_sha && !landed_tip {
		return Err(format!(
			"Refinery journal base `{}` does not match host HEAD `{host_head}`; refusing to reset stale tip `{tip}`",
			entry.base_sha
		));
	}
	refinery_guards::ensure_host_tree_clean(layout).map_err(|e| e.to_string())?;
	refinery_guards::ensure_refinery_worktree_clean(layout)?;
	let backup = refinery_guards::backup_refinery_tip(layout, entry.phase.as_str())?
		.ok_or_else(|| "no Refinery tip to back up before reset".to_string())?;
	refinery_guards::reset_refinery_tip(layout, host_head)?;
	if refinery_guards::refinery_tip(layout)?.as_deref() != Some(host_head) {
		return Err(format!(
			"Refinery tip was not reset to base `{host_head}` after backup `{backup}`"
		));
	}
	Ok(Some(backup))
}

fn recovered_landed_outcome(entry: &JournalEntry, verified_sha: &str) -> RefineryOutcome {
	let merged_branches: Vec<String> = entry
		.verified_candidates
		.iter()
		.map(|c| c.branch.clone())
		.collect();
	let failed_branches = entry
		.outcome
		.as_ref()
		.map(|o| o.failed_branches.clone())
		.unwrap_or_else(|| entry.diagnostics.clone());
	let short_sha = &verified_sha[..verified_sha.len().min(10)];
	let mut summary = format!(
		"Refinery recovered batch from journal: host already contains verified commit `{short_sha}` with {} merged branch(es); no verification was rerun.",
		merged_branches.len()
	);
	if !merged_branches.is_empty() {
		summary.push_str(&format!("\n  branches: {}", merged_branches.join(", ")));
	}
	if !failed_branches.is_empty() {
		summary.push_str(&format!(
			"\n  {} branch(es) previously isolated/rejected",
			failed_branches.len()
		));
	}
	RefineryOutcome {
		merged_branches,
		merged_commit: Some(verified_sha.to_string()),
		failed_branches,
		fast_forwarded_host: true,
		summary,
	}
}

/// Replay a terminal/verified journal only for the same batch; an empty queue is a caller that
/// has no candidates of its own and may safely reuse the journalled outcome.
fn replay_allowed(candidates: &[RefineryCandidate], journalled: &[RefineryCandidate]) -> bool {
	candidates.is_empty() || same_batch(candidates, journalled)
}

/// Compare full candidate identity, not just branch names: a changed label, worktree, or
/// acceptance filter is a different Convoy and must not inherit a previous outcome.
fn same_batch(left: &[RefineryCandidate], right: &[RefineryCandidate]) -> bool {
	if left.len() != right.len() {
		return false;
	}
	fn identity(c: &RefineryCandidate) -> (&str, &str, Option<&Path>, Option<&str>) {
		(
			c.label.as_str(),
			c.branch.as_str(),
			c.worktree_git_root.as_deref(),
			c.acceptance_filter.as_deref(),
		)
	}
	let mut left: Vec<_> = left.iter().map(identity).collect();
	let mut right: Vec<_> = right.iter().map(identity).collect();
	left.sort_unstable();
	right.sort_unstable();
	left == right
}

fn is_ancestor(git_root: &Path, ancestor: &str, descendant: &str) -> bool {
	run_git(
		git_root,
		&["merge-base", "--is-ancestor", ancestor, descendant],
	)
	.is_ok()
}
