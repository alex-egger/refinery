//! Announcing a prepared worker: its registry record, its control channels, and the queued
//! event that tells the rest of the harness it exists.

use std::sync::atomic::Ordering;

use tokio::sync::{mpsc, watch};

use crate::{
	model::ModelSpec,
	swarm::worktree::{TaskScope, TaskWorktree},
};

use super::super::super::control::{SUBAGENT_HANDLES, SubagentControlHandle};
use super::super::super::state::{
	QUEUED_SUBAGENTS, SUBAGENT_EVENT_TX, SubagentNotification, SubagentRecord,
	register_subagent_record,
};

/// Everything the registry record needs to know about a prepared-but-unspawned worker.
pub(super) struct Registration<'a> {
	pub(super) task_id: usize,
	pub(super) role: &'a str,
	pub(super) model: &'a ModelSpec,
	pub(super) prompt: &'a str,
	pub(super) background: bool,
	pub(super) interactive_session: Option<u64>,
	pub(super) max_turns: usize,
	pub(super) scope: &'a TaskScope,
	pub(super) task_worktree: Option<&'a TaskWorktree>,
	pub(super) base_revision: Option<&'a str>,
	pub(super) required_tools: &'a [String],
}

/// The receiving ends of the control channels, which only the spawned worker holds.
pub(super) struct Queued {
	pub(super) cancel_rx: watch::Receiver<bool>,
	pub(super) steer_rx: mpsc::UnboundedReceiver<String>,
}

/// Record the worker as queued, hand its control channels to the registry, and announce it.
pub(super) fn announce(reg: Registration<'_>) -> Queued {
	let Registration {
		task_id,
		role,
		model,
		prompt,
		background,
		interactive_session,
		max_turns,
		scope,
		task_worktree,
		base_revision,
		required_tools,
	} = reg;

	QUEUED_SUBAGENTS.fetch_add(1, Ordering::SeqCst);

	register_subagent_record(SubagentRecord {
		id: task_id,
		role: role.to_string(),
		model: model.to_string(),
		prompt: prompt.to_string(),
		status: "queued".to_string(),
		background,
		interactive_session,
		max_turns,
		owns: scope.owns.clone(),
		reads: scope.reads.clone(),
		branch: task_worktree.map(|wt| wt.branch.clone()),
		worktree: task_worktree.map(|wt| wt.worktree_crate_root.display().to_string()),
		base_revision: base_revision.map(str::to_string),
		required_tools: required_tools.to_vec(),
		..Default::default()
	});

	let (cancel_tx, cancel_rx) = watch::channel(false);
	let (steer_tx, steer_rx) = mpsc::unbounded_channel();
	if let Ok(mut handles) = SUBAGENT_HANDLES.write() {
		handles.push((
			task_id,
			SubagentControlHandle {
				cancel_tx,
				steer_tx,
			},
		));
	}

	let _ = SUBAGENT_EVENT_TX.send(SubagentNotification::Queued { id: task_id });

	Queued {
		cancel_rx,
		steer_rx,
	}
}
