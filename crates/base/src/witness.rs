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
mod tests;
