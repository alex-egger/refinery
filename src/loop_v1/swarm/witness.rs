//! Deterministic Rust Witness: detects repetitive tool-call loops and consecutive error streaks
//! in cheap worker subagents without spending extra LLM tokens on patrol agents.

use std::collections::VecDeque;

/// Maximum identical `(tool_name, args_fingerprint)` calls tolerated inside the sliding window
/// before the Witness injects a corrective warning or halts the spinning worker.
const LOOP_WARN_THRESHOLD: usize = 3;
const LOOP_ABORT_THRESHOLD: usize = 5;

/// Consecutive tool-execution error threshold before injecting a corrective nudge or aborting.
const ERROR_STREAK_WARN: usize = 4;
const ERROR_STREAK_ABORT: usize = 7;

const RECENT_CALL_WINDOW: usize = 8;

/// Decision returned by [`WitnessState::observe_tool_outcome`] after each subagent tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WitnessVerdict {
	/// Normal execution; no anomalies detected.
	Healthy,
	/// Inject a corrective steering warning before the next model turn.
	Nudge(String),
	/// Abort the subagent run immediately to stop token waste.
	Abort(String),
}

/// Per-run sliding-window state stored in `rig`'s [`Scratchpad`](rig::agent::Scratchpad).
#[derive(Debug, Clone, Default)]
pub struct WitnessState {
	recent_calls: VecDeque<(String, u64)>,
	consecutive_errors: usize,
	loop_warned: bool,
	error_warned: bool,
}

impl WitnessState {
	/// Fast FNV-1a 64-bit hash so we don't retain large tool argument strings in memory.
	fn hash_str(s: &str) -> u64 {
		let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
		for b in s.as_bytes() {
			hash ^= u64::from(*b);
			hash = hash.wrapping_mul(0x0100_0000_01b3);
		}
		hash
	}

	/// Read-only lifecycle polls are legitimate waiting behavior, so they never occupy a slot
	/// in the recent-call loop window (and therefore cannot trigger or hide a loop).
	/// `delegate_task` accepts only exact lowercase action names; `swarm_orchestrate` follows
	/// its own dispatcher and trims/case-folds the action before matching.
	fn is_exempt_poll(tool_name: &str, raw_args: &str) -> bool {
		let Ok(value) = serde_json::from_str::<serde_json::Value>(raw_args) else {
			return false;
		};
		let Some(action) = value.get("action").and_then(serde_json::Value::as_str) else {
			return false;
		};
		match tool_name {
			"delegate_task" => matches!(action, "status" | "list" | "result"),
			"swarm_orchestrate" => {
				let action = action.trim().to_ascii_lowercase();
				match action.as_str() {
					"list" | "show" => true,
					"scheduler" => match value.get("scheduler_action") {
						// Omitted scheduler_action has the native dispatcher's status default.
						None => true,
						Some(serde_json::Value::String(operation)) => {
							operation.trim().eq_ignore_ascii_case("status")
						}
						_ => false,
					},
					_ => false,
				}
			}
			_ => false,
		}
	}

	/// Record a completed tool call `(tool_name, raw_args, is_error)` and return a [`WitnessVerdict`].
	pub fn observe_tool_outcome(
		&mut self,
		tool_name: &str,
		raw_args: &str,
		is_error: bool,
	) -> WitnessVerdict {
		if !Self::is_exempt_poll(tool_name, raw_args) {
			let args_hash = Self::hash_str(raw_args.trim());
			if self.recent_calls.len() >= RECENT_CALL_WINDOW {
				self.recent_calls.pop_front();
			}
			self.recent_calls
				.push_back((tool_name.to_string(), args_hash));

			let identical_count = self
				.recent_calls
				.iter()
				.filter(|(n, h)| n == tool_name && *h == args_hash)
				.count();

			if identical_count >= LOOP_ABORT_THRESHOLD {
				return WitnessVerdict::Abort(format!(
					"Witness halted spinning worker: `{tool_name}` invoked {identical_count} times with identical arguments"
				));
			}
			if identical_count >= LOOP_WARN_THRESHOLD && !self.loop_warned {
				self.loop_warned = true;
				return WitnessVerdict::Nudge(format!(
					"[WITNESS LOOP WARNING]: You have called `{tool_name}` {identical_count} times with identical arguments. \
					 Stop repeating the same call—change your approach, inspect different lines/symbols, or call `escalate_blocker` if blocked."
				));
			}
		}

		if is_error {
			self.consecutive_errors += 1;
			if self.consecutive_errors >= ERROR_STREAK_ABORT {
				return WitnessVerdict::Abort(format!(
					"Witness halted worker after {} consecutive tool errors (last tool: `{tool_name}`)",
					self.consecutive_errors
				));
			}
			if self.consecutive_errors >= ERROR_STREAK_WARN && !self.error_warned {
				self.error_warned = true;
				return WitnessVerdict::Nudge(format!(
					"[WITNESS ERROR STREAK WARNING]: {} consecutive tool calls returned errors (latest: `{tool_name}`). \
					 Re-read current `LINE#HASH` anchors with `read_file` before editing, or call `escalate_blocker` if blocked.",
					self.consecutive_errors
				));
			}
		} else {
			self.consecutive_errors = 0;
			self.error_warned = false;
		}

		WitnessVerdict::Healthy
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn witness_nudges_then_aborts_on_identical_tool_loops() {
		let mut w = WitnessState::default();
		assert_eq!(
			w.observe_tool_outcome("read_file", r#"{"file":"a.rs"}"#, false),
			WitnessVerdict::Healthy
		);
		assert_eq!(
			w.observe_tool_outcome("read_file", r#"{"file":"a.rs"}"#, false),
			WitnessVerdict::Healthy
		);
		assert!(matches!(
			w.observe_tool_outcome("read_file", r#"{"file":"a.rs"}"#, false),
			WitnessVerdict::Nudge(_)
		));
		assert_eq!(
			w.observe_tool_outcome("read_file", r#"{"file":"a.rs"}"#, false),
			WitnessVerdict::Healthy
		);
		assert!(matches!(
			w.observe_tool_outcome("read_file", r#"{"file":"a.rs"}"#, false),
			WitnessVerdict::Abort(_)
		));
	}

	#[test]
	fn witness_tracks_and_resets_consecutive_error_streaks() {
		let mut w = WitnessState::default();
		for idx in 0..3 {
			assert_eq!(
				w.observe_tool_outcome("patch_lines", &format!("{idx}"), true),
				WitnessVerdict::Healthy
			);
		}
		assert!(matches!(
			w.observe_tool_outcome("patch_lines", "3", true),
			WitnessVerdict::Nudge(_)
		));
		// A single clean call resets the streak.
		assert_eq!(
			w.observe_tool_outcome("read_file", "clean", false),
			WitnessVerdict::Healthy
		);
		assert_eq!(w.consecutive_errors, 0);
	}

	fn assert_counts_as_loop_call(tool_name: &str, raw_args: &str) {
		let mut w = WitnessState::default();
		for call in 1..=LOOP_ABORT_THRESHOLD {
			let verdict = w.observe_tool_outcome(tool_name, raw_args, false);
			if call == LOOP_WARN_THRESHOLD {
				assert!(
					matches!(verdict, WitnessVerdict::Nudge(_)),
					"expected loop nudge for {tool_name} {raw_args}, got {verdict:?}"
				);
			} else if call == LOOP_ABORT_THRESHOLD {
				assert!(
					matches!(verdict, WitnessVerdict::Abort(_)),
					"expected loop abort for {tool_name} {raw_args}, got {verdict:?}"
				);
			} else {
				assert_eq!(verdict, WitnessVerdict::Healthy);
			}
		}
		assert_eq!(w.recent_calls.len(), LOOP_ABORT_THRESHOLD);
	}

	#[test]
	fn witness_exempts_delegate_task_status_list_and_result_polls() {
		let mut w = WitnessState::default();
		let polls = [
			r#"{"action":"status"}"#,
			r#"{"action":"list","limit":50}"#,
			r#"{"action":"result","task_id":7}"#,
		];
		for _ in 0..(RECENT_CALL_WINDOW * 4) {
			for poll in polls {
				assert_eq!(
					w.observe_tool_outcome("delegate_task", poll, false),
					WitnessVerdict::Healthy
				);
			}
		}
		assert!(w.recent_calls.is_empty());
		assert!(!w.loop_warned);
	}

	#[test]
	fn witness_exempts_swarm_and_scheduler_status_polls() {
		let mut w = WitnessState::default();
		let polls = [
			r#"{"action":"LIST"}"#,
			r#"{"action":" list "}"#,
			r#"{"action":"ShOw","convoy_id":3}"#,
			r#"{"action":" SHOW\n"}"#,
			r#"{"action":"scheduler"}"#,
			r#"{"action":" SCHEDULER ","scheduler_action":"STATUS"}"#,
			r#"{"action":"scheduler","scheduler_action":" status \n","convoy_id":"c"}"#,
		];
		for _ in 0..(RECENT_CALL_WINDOW * 4) {
			for poll in polls {
				assert_eq!(
					w.observe_tool_outcome("swarm_orchestrate", poll, false),
					WitnessVerdict::Healthy
				);
			}
		}
		assert!(w.recent_calls.is_empty());
		assert!(!w.loop_warned);
	}

	#[test]
	fn witness_still_counts_spawn_create_and_dispatch_calls() {
		assert_counts_as_loop_call("delegate_task", r#"{"action":"run","task":"x"}"#);
		assert_counts_as_loop_call("delegate_task", r#"{"action":"delegate","task":"x"}"#);
		// delegate_task polls are exact-lowercase only: no case folding or trimming.
		assert_counts_as_loop_call("delegate_task", r#"{"action":"STATUS"}"#);
		assert_counts_as_loop_call("delegate_task", r#"{"action":"list "}"#);
		assert_counts_as_loop_call(
			"swarm_orchestrate",
			r#"{"action":"create","title":"T","goal":"G"}"#,
		);
		assert_counts_as_loop_call(
			"swarm_orchestrate",
			r#"{"action":"dispatch","convoy_id":1}"#,
		);
		assert_counts_as_loop_call(
			"swarm_orchestrate",
			r#"{"action":"formula","formula":"recon-plan-execute"}"#,
		);
		for operation in ["pause", "resume", "start"] {
			assert_counts_as_loop_call(
				"swarm_orchestrate",
				&format!(
					r#"{{"action":"scheduler","scheduler_action":"{operation}","convoy_id":"c"}}"#
				),
			);
		}
		assert_counts_as_loop_call(
			"swarm_orchestrate",
			r#"{"action":"scheduler","scheduler_action":"unknown"}"#,
		);
		assert_counts_as_loop_call(
			"swarm_orchestrate",
			r#"{"action":"scheduler","scheduler_action":7}"#,
		);
	}

	#[test]
	fn witness_malformed_or_non_string_args_are_not_exempt() {
		for raw_args in [
			"not json",
			"",
			r#"{"action":"list""#,
			r#"{"action":7}"#,
			r#"{"action":null}"#,
			r#"{"action":["list"]}"#,
			r#"{"other":"status"}"#,
			r#"{"nested":{"action":"status"}}"#,
		] {
			assert_counts_as_loop_call("delegate_task", raw_args);
			assert_counts_as_loop_call("swarm_orchestrate", raw_args);
		}
	}

	#[test]
	fn witness_polls_do_not_dilute_interleaved_non_poll_loops() {
		let mut w = WitnessState::default();
		let edit = r#"{"file":"a.rs"}"#;
		for _ in 0..(LOOP_WARN_THRESHOLD - 1) {
			assert_eq!(
				w.observe_tool_outcome("read_file", edit, false),
				WitnessVerdict::Healthy
			);
			assert_eq!(
				w.observe_tool_outcome("delegate_task", r#"{"action":"status"}"#, false),
				WitnessVerdict::Healthy
			);
		}
		assert!(matches!(
			w.observe_tool_outcome("read_file", edit, false),
			WitnessVerdict::Nudge(_)
		));

		// A burst of polls must not evict the earlier read_file calls from the window.
		for _ in 0..(RECENT_CALL_WINDOW * 2) {
			assert_eq!(
				w.observe_tool_outcome("swarm_orchestrate", r#"{"action":"LIST"}"#, false),
				WitnessVerdict::Healthy
			);
		}
		assert_eq!(w.recent_calls.len(), LOOP_WARN_THRESHOLD);
		assert_eq!(
			w.observe_tool_outcome("read_file", edit, false),
			WitnessVerdict::Healthy
		);
		assert!(matches!(
			w.observe_tool_outcome("read_file", edit, false),
			WitnessVerdict::Abort(_)
		));
	}

	#[test]
	fn witness_polling_errors_still_drive_the_error_streak() {
		let mut w = WitnessState::default();
		for idx in 0..(ERROR_STREAK_WARN - 1) {
			let args = format!(r#"{{"action":"result","task_id":{idx}}}"#);
			assert_eq!(
				w.observe_tool_outcome("delegate_task", &args, true),
				WitnessVerdict::Healthy
			);
		}
		assert!(matches!(
			w.observe_tool_outcome(
				"delegate_task",
				r#"{"action":"result","task_id":3}"#,
				true
			),
			WitnessVerdict::Nudge(_)
		));
		assert_eq!(w.consecutive_errors, ERROR_STREAK_WARN);
		assert!(w.recent_calls.is_empty());

		// A successful poll resets the streak exactly like any other clean tool call.
		assert_eq!(
			w.observe_tool_outcome("swarm_orchestrate", r#"{"action":" LIST "}"#, false),
			WitnessVerdict::Healthy
		);
		assert_eq!(w.consecutive_errors, 0);
		assert!(!w.error_warned);

		for idx in 0..ERROR_STREAK_ABORT {
			let args = format!(r#"{{"action":"show","convoy_id":{idx}}}"#);
			let verdict = w.observe_tool_outcome("swarm_orchestrate", &args, true);
			if idx + 1 == ERROR_STREAK_WARN {
				assert!(matches!(verdict, WitnessVerdict::Nudge(_)));
			} else if idx + 1 == ERROR_STREAK_ABORT {
				assert!(matches!(verdict, WitnessVerdict::Abort(_)));
			} else {
				assert_eq!(verdict, WitnessVerdict::Healthy);
			}
		}
		assert_eq!(w.consecutive_errors, ERROR_STREAK_ABORT);
		assert!(w.recent_calls.is_empty());
	}
}
