//! Out-of-band background job events consumed by the interactive session loop.

use std::{
	collections::{HashSet, VecDeque},
	time::{Duration, Instant},
};

use ratatui::{
	style::Style,
	text::{Line, Span},
};
use tokio::sync::broadcast::error::RecvError;

use crate::{
	Result,
	loop_v1::{
		agent::{session, swarm_commands},
		swarm::delegate::{SubagentNotification, SubagentRecord, get_subagent_record},
		tui::{
			InlineTui,
			theme::{ACCENT_OK, ACCENT_WARN, TEXT_DIM, TEXT_MUTED},
		},
	},
};

/// Cadence for reconciling terminal background records while the live stream is closed.
///
/// The frame timer ticks every 33ms; sweeping four times a second keeps recovery responsive
/// without re-locking the registry on every frame.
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
	tui: &mut InlineTui,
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
	tui.commit_system_note(
		title,
		vec![Line::from(Span::styled(
			message,
			Style::default().fg(ACCENT_WARN),
		))],
	)?;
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
	tui: &mut InlineTui,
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
				vec![
					Span::styled("  ✓ ", Style::default().fg(ACCENT_OK)),
					Span::styled(summary, Style::default().fg(TEXT_MUTED)),
				],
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
				vec![Span::styled(
					format!("   {directive}"),
					Style::default().fg(TEXT_MUTED),
				)],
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
				vec![Span::styled(
					"   its output so far is still readable with `delegate_task(action: 'result')`",
					Style::default().fg(TEXT_DIM),
				)],
			)?;
		}
		SubagentNotification::Queued { .. } | SubagentNotification::Started { .. } => {}
	}

	Ok(())
}

/// Render a deferred swarm job result delivered over its unbounded sink.
pub(super) fn handle_swarm_job(
	tui: &mut InlineTui,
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
mod tests {
	use super::*;

	#[test]
	fn a_subagent_is_named_by_its_role_when_its_record_holds_one() {
		assert_eq!(label(7, Some("research")), "#7 (research)");
		assert_eq!(label(7, Some("")), "#7");
		assert_eq!(label(7, None), "#7");
	}

	#[test]
	fn closed_stream_sweeps_at_cadence_while_active_or_queued() {
		let start = Instant::now();
		let mut tracker = ClosedStreamResync::started(start);

		assert!(!tracker.poll_resync(start + CLOSED_STREAM_RESYNC_CADENCE / 2, 1, 0));
		assert!(tracker.poll_resync(start + CLOSED_STREAM_RESYNC_CADENCE, 1, 0));
		assert!(!tracker.poll_resync(
			start + CLOSED_STREAM_RESYNC_CADENCE + Duration::from_millis(1),
			1,
			0
		));
		assert!(tracker.poll_resync(start + 2 * CLOSED_STREAM_RESYNC_CADENCE, 0, 1));
	}

	#[test]
	fn closed_stream_stops_after_one_final_sweep_once_pool_drains() {
		let start = Instant::now();
		let mut tracker = ClosedStreamResync::started(start);
		let busy = start + CLOSED_STREAM_RESYNC_CADENCE;
		let idle = busy + CLOSED_STREAM_RESYNC_CADENCE;

		assert!(tracker.poll_resync(busy, 1, 0));
		assert!(tracker.poll_resync(idle, 0, 2));

		// The counters can drop before the terminal record is written, so the first idle
		// observation only arms the final sweep.
		let drained = idle + CLOSED_STREAM_RESYNC_CADENCE;
		assert!(!tracker.poll_resync(drained, 0, 0));
		let final_sweep = drained + CLOSED_STREAM_RESYNC_CADENCE;
		assert!(tracker.poll_resync(final_sweep, 0, 0));
		for missed in 1..5 {
			assert!(!tracker.poll_resync(
				final_sweep + missed * CLOSED_STREAM_RESYNC_CADENCE,
				0,
				0
			));
		}
	}

	#[test]
	fn closed_stream_rearms_when_new_workers_arrive_after_draining() {
		let start = Instant::now();
		let mut tracker = ClosedStreamResync::started(start);
		let drained = start + CLOSED_STREAM_RESYNC_CADENCE;
		assert!(!tracker.poll_resync(drained, 0, 0));
		let final_sweep = drained + CLOSED_STREAM_RESYNC_CADENCE;
		assert!(tracker.poll_resync(final_sweep, 0, 0));

		let rearmed = final_sweep + CLOSED_STREAM_RESYNC_CADENCE;
		assert!(tracker.poll_resync(rearmed, 0, 1));
		assert!(!tracker.poll_resync(rearmed + CLOSED_STREAM_RESYNC_CADENCE, 0, 0));
	}

	#[test]
	fn wakeup_promotion_uses_only_the_origin_sessions_counts() {
		let mut busy_pending = vec![11];
		let mut busy_queue = VecDeque::new();
		let mut busy_announced = HashSet::new();
		promote_background_wakeups_with_counts(
			0,
			1,
			&mut busy_pending,
			&mut busy_queue,
			&mut busy_announced,
		);
		assert_eq!(busy_pending, vec![11]);
		assert!(busy_queue.is_empty());
		assert!(busy_announced.is_empty());

		let mut idle_pending = vec![21, 22];
		let mut idle_queue = VecDeque::new();
		let mut idle_announced = HashSet::new();
		promote_background_wakeups_with_counts(
			0,
			0,
			&mut idle_pending,
			&mut idle_queue,
			&mut idle_announced,
		);
		assert!(idle_pending.is_empty());
		assert_eq!(idle_queue.len(), 1);
		assert!(idle_queue[0].contains("#21, #22"));
		assert_eq!(idle_announced, HashSet::from([21, 22]));
	}
}
