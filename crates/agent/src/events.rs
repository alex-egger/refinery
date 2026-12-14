//! Out-of-band background job events consumed by the interactive session loop.

use std::{
	collections::{HashSet, VecDeque},
	time::{Duration, Instant},
};

use ratatui::text::Line;
use tokio::sync::broadcast::error::RecvError;

use crate::{session, swarm_commands};
use refinery_base::Result;
use refinery_swarm::delegate::{SubagentNotification, SubagentRecord, get_subagent_record};
use refinery_tui::FrontEnd;
use refinery_tui::cards::{dim, muted, ok, warn};

/// Cadence for reconciling terminal background records while the live stream is closed.
///
/// The frame timer ticks sixty times a second; sweeping four times a second keeps recovery
/// responsive without re-locking the registry on every frame.
const CLOSED_STREAM_RESYNC_CADENCE: Duration = Duration::from_millis(250);

/// Schedules registry reconciliation after the subagent notification stream closes.
///
/// A close can arrive while background workers are still running, so terminal records written
/// after the close would otherwise never reach the pending wakeup list. Sweeps stop once the
/// pool has been idle for a full cadence window (the final sweep catches records published just
/// after the counters drop) and re-arm if new work arrives over the closed stream.
#[derive(Debug)]
pub(super) struct ClosedStreamResync {
	last_sweep: Instant,
	idle_since: Option<Instant>,
	done: bool,
}

impl ClosedStreamResync {
	/// Start tracking immediately after the initial reconciliation performed on stream close.
	pub(super) fn started(now: Instant) -> Self {
		Self {
			last_sweep: now,
			idle_since: None,
			done: false,
		}
	}

	/// Returns whether a registry sweep is due now and advances the schedule accordingly.
	///
	/// Callers should run [`resync_background_wakeups`] when this returns true. Both live counts
	/// are passed in so eligibility can be tested without touching the global registry.
	pub(super) fn poll_resync(&mut self, now: Instant, active: usize, queued: usize) -> bool {
		let busy = active > 0 || queued > 0;
		if busy {
			self.done = false;
			self.idle_since = None;
		} else if self.done {
			return false;
		}

		if now.saturating_duration_since(self.last_sweep) < CLOSED_STREAM_RESYNC_CADENCE {
			return false;
		}

		if busy {
			self.last_sweep = now;
			return true;
		}

		// Wait a full cadence after the pool first looks idle: the active counter is
		// decremented before the worker's terminal record is written.
		let idle_since = *self.idle_since.get_or_insert(now);
		if now.saturating_duration_since(idle_since) < CLOSED_STREAM_RESYNC_CADENCE {
			return false;
		}

		self.last_sweep = now;
		self.done = true;
		true
	}
}

/// Turn a batch of finished background subagents into a follow-up prompt once this
/// tab's attributed pool is idle. Callers guard with no active turn / empty prompt queue.
pub(super) fn promote_background_wakeups(
	session_id: u64,
	pending_bg_wakeups: &mut Vec<usize>,
	queued_prompts: &mut VecDeque<String>,
	announced_bg_wakeups: &mut HashSet<usize>,
) {
	let (active, queued, _) = session::subagent_counts_for_session(session_id);
	promote_background_wakeups_with_counts(
		active,
		queued,
		pending_bg_wakeups,
		queued_prompts,
		announced_bg_wakeups,
	);
}

fn promote_background_wakeups_with_counts(
	active: usize,
	queued: usize,
	pending_bg_wakeups: &mut Vec<usize>,
	queued_prompts: &mut VecDeque<String>,
	announced_bg_wakeups: &mut HashSet<usize>,
) {
	if active > 0 || queued > 0 {
		return;
	}
	let finished_ids = std::mem::take(pending_bg_wakeups);
	if finished_ids.is_empty() {
		return;
	}
	let finished_labels: Vec<String> =
		finished_ids.iter().map(|id| format!("#{id}")).collect();
	announced_bg_wakeups.extend(finished_ids);
	queued_prompts.push_back(format!(
		"[background subagent pool completed ({})]: Inspect outcomes via `delegate_task(action: 'result', task_id: ...)` (or `action: 'list'`) and synthesize the findings for the user.",
		finished_labels.join(", ")
	));
}

/// Merge terminal background IDs already present in the registry into the pending wakeup list.
///
/// Called when the notification stream reports dropped events or closes, so a completed worker
/// still produces exactly one follow-up prompt. IDs already announced are never replayed.
pub(super) fn resync_background_wakeups(
	session_id: u64,
	pending_bg_wakeups: &mut Vec<usize>,
	announced_bg_wakeups: &HashSet<usize>,
) {
	let mut ids = SubagentRecord::terminal_background_ids_for_session(session_id);
	if session_id == session::MAIN_SESSION_ID {
		ids.extend(
			SubagentRecord::terminal_background_ids()
				.into_iter()
				.filter(|id| SubagentRecord::interactive_session_for_task(*id).is_none()),
		);
		ids.sort_unstable();
		ids.dedup();
	}
	for id in ids {
		if !announced_bg_wakeups.contains(&id) && !pending_bg_wakeups.contains(&id) {
			pending_bg_wakeups.push(id);
		}
	}
}

/// Surface a dropped/closed subagent notification stream and recover from the registry.
///
/// Returns whether the stream is still usable; a closed stream must be disabled by the caller to
/// avoid spinning on immediate `RecvError::Closed` results.
pub(super) fn handle_subagent_stream_error(
	error: RecvError,
	tui: &mut dyn FrontEnd,
) -> Result<bool> {
	let (title, message, still_open) = match error {
		RecvError::Lagged(skipped) => (
			"subagent events lagged",
			format!(
				"notification stream skipped {skipped} event(s); reconciled pending wakeups from the subagent registry"
			),
			true,
		),
		RecvError::Closed => (
			"subagent events closed",
			"notification stream closed; reconciled pending wakeups from the subagent registry (no further live updates)"
				.to_string(),
			false,
		),
	};
	tui.commit_system_note(title, vec![Line::from(warn(message))])?;
	Ok(still_open)
}

/// Resolve the origin before consuming a notification. Legacy records are main-tab work.
pub(super) fn subagent_notification_session(notif: &SubagentNotification) -> u64 {
	let id = match notif {
		SubagentNotification::Queued { id, .. }
		| SubagentNotification::Started { id, .. }
		| SubagentNotification::Completed { id, .. }
		| SubagentNotification::Failed { id, .. }
		| SubagentNotification::Cancelled { id, .. }
		| SubagentNotification::Steered { id, .. }
		| SubagentNotification::Progress { id, .. } => *id,
	};
	session::origin_session_id(SubagentRecord::interactive_session_for_task(id))
}

/// How a line names a subagent: its number, and the role its record holds for it.
fn label(id: usize, role: Option<&str>) -> String {
	match role {
		Some(role) if !role.is_empty() => format!("#{id} ({role})"),
		_ => format!("#{id}"),
	}
}

/// The role a kept record holds for a subagent, and nothing once the record is gone.
fn role_of(id: usize) -> Option<String> {
	get_subagent_record(id).map(|record| record.role)
}

/// Render a subagent lifecycle notification into TUI scrollback and record background
/// completion IDs plus accounting deltas.
pub(super) fn handle_subagent_notification(
	notif: SubagentNotification,
	tui: &mut dyn FrontEnd,
	pending_bg_wakeups: &mut Vec<usize>,
	session_cost: &mut f64,
	session_tokens: &mut u64,
	session_cached_tokens: &mut u64,
) -> Result<()> {
	match notif {
		SubagentNotification::Completed {
			id,
			elapsed_ms,
			summary,
			background,
		} => {
			if background && !pending_bg_wakeups.contains(&id) {
				pending_bg_wakeups.push(id);
			}
			let duration_str = format!("{:.1}s", (elapsed_ms as f64) / 1000.0);
			tui.commit_note_line(
				&format!(
					"subagent {} done in {duration_str}",
					label(id, role_of(id).as_deref())
				),
				vec![ok("  ✓ "), muted(summary)],
			)?;
		}
		SubagentNotification::Failed {
			id,
			elapsed_ms,
			error,
			background,
		} => {
			if background && !pending_bg_wakeups.contains(&id) {
				pending_bg_wakeups.push(id);
			}
			let duration_str = format!("{:.1}s", (elapsed_ms as f64) / 1000.0);
			tui.commit_error(&format!(
				"subagent {} failed after {duration_str}: {error}",
				label(id, role_of(id).as_deref())
			))?;
		}
		SubagentNotification::Steered { id, directive } => {
			tui.commit_note_line(
				&format!("subagent {} steered", label(id, role_of(id).as_deref())),
				vec![muted(format!("   {directive}"))],
			)?;
		}
		SubagentNotification::Progress {
			delta_tokens,
			delta_cached_tokens,
			delta_cost_usd,
			..
		} => {
			*session_tokens = session_tokens.saturating_add(delta_tokens);
			*session_cached_tokens = session_cached_tokens.saturating_add(delta_cached_tokens);
			if delta_cost_usd.is_finite() && delta_cost_usd > 0.0 {
				*session_cost += delta_cost_usd;
			}
		}
		SubagentNotification::Cancelled {
			id,
			elapsed_ms,
			background,
		} => {
			if background && !pending_bg_wakeups.contains(&id) {
				pending_bg_wakeups.push(id);
			}
			let duration_str = format!("{:.1}s", (elapsed_ms as f64) / 1000.0);
			tui.commit_note_line(
				&format!(
					"subagent {} cancelled after {duration_str}",
					label(id, role_of(id).as_deref())
				),
				vec![dim(
					"   its output so far is still readable with `delegate_task(action: 'result')`",
				)],
			)?;
		}
		SubagentNotification::Queued { .. } | SubagentNotification::Started { .. } => {}
	}

	Ok(())
}

/// Render a deferred swarm job result delivered over its unbounded sink.
pub(super) fn handle_swarm_job(
	tui: &mut dyn FrontEnd,
	job: swarm_commands::SwarmJobMessage,
	session: u64,
) -> Result<(u64, f64)> {
	// A job from a closed session must never render into a later one, even if a stale sender
	// makes it onto the current channel.
	let usage = if job.session == session {
		(job.delta_tokens, job.delta_cost)
	} else {
		(0, 0.0)
	};
	if job.session == session {
		swarm_commands::render_swarm_job_result(tui, job.result)?;
	}
	Ok(usage)
}

#[cfg(test)]
mod tests;
