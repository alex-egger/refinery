//! Budget-exhaustion warnings, tail notices, steering directives, and escalation signals.

/// Sentinel prefix emitted by `escalate_blocker` so [`super::BudgetEnforcementHook`]
/// immediately terminates the worker's turn cleanly without burning extra completion tokens.
pub const ESCALATION_SIGNAL_PREFIX: &str = "[[SWARM_ESCALATION_TRIGGERED]]:";

/// Sentinel prefix a briefed run's ending tool puts on its result: what follows the marker is the
/// run's report, and the budget hook stops the run there instead of spending another turn.
pub const FINAL_MARKER: &str = "[[FINAL]]:";

/// Warning used when a session-spend cap is already exhausted before the first turn.
pub(super) fn session_start_reason(live_cost: f64, cap: f64) -> String {
	format!(
		"session cost budget reached (${live_cost:.4} / ${cap:.2}) — raise or clear with `/budget cost <usd|off>`"
	)
}

/// Warning used when the configured turn ceiling has been passed.
pub(super) fn turn_reason(max_turns: usize) -> String {
	format!("turn budget reached ({max_turns}/{max_turns} tool-calling steps)")
}

/// Warning used when accumulated turn tokens have reached their ceiling.
pub(super) fn token_reason(used: u64, cap: u64) -> String {
	format!("token budget reached ({used} / {cap} tokens)")
}

/// Warning used when accumulated turn spend has reached its ceiling.
pub(super) fn turn_spend_reason(used: f64, cap: f64) -> String {
	format!("turn spend budget reached (${used:.4} / ${cap:.4})")
}

/// Warning used when live session spend has reached its ceiling.
pub(super) fn session_spend_reason(live_cost: f64, cap: f64) -> String {
	format!("session spend budget reached (${live_cost:.4} / ${cap:.2})")
}

/// Said once when a run has spent ninety percent of a dollar cap: how much is left, and to
/// finish and report. `what` names the cap the dollars belong to, as `task` or `session`.
pub(super) fn cost_warning(what: &str, used: f64, cap: f64) -> String {
	let left = (cap - used).max(0.0);
	format!(
		"[{what} DOLLAR BUDGET AT 90% — FINISH AND REPORT]: ${used:.4} of ${cap:.2} spent, \
		 ${left:.2} left. Finish the task and report now."
	)
}

/// Said once for a run whose hosted model priced nothing: what that does to the run's dollar
/// total and to the cap that watches it. A model on this machine prices nothing because
/// nobody charges for it, so its runs keep quiet.
pub(super) fn unpriced_notice(model: &str) -> String {
	format!(
		"the provider reported no price for a call on {model}; this run's dollar total leaves \
		 such calls out, and the session cap cannot see them"
	)
}

/// Tail notice injected into the final synthesis completion when soft landing is enabled.
pub(super) fn synthesis_notice(reason: &str, steered: &[String]) -> String {
	let mut notice = format!(
		"[EXECUTION BUDGET REACHED — FINAL SYNTHESIS STEP]: {reason}.\n\
		 Tools are disabled for this final step. Do NOT attempt further tool calls. \
		 Synthesize a clear, thorough summary of everything discovered, modified, \
		 verified, and any remaining follow-up items based on the completed steps above."
	);
	if !steered.is_empty() {
		notice.push_str("\n\n[LIVE STEERING DIRECTIVES]:\n- ");
		notice.push_str(&steered.join("\n- "));
	}
	notice
}

/// Standalone steering block appended to a pending notice when no budget cap fired.
pub(super) fn steering_directive_block(steered: &[String]) -> String {
	format!(
		"[LIVE STEERING DIRECTIVE — adapt your remaining steps accordingly]:\n- {}",
		steered.join("\n- ")
	)
}

/// Ceiling on a goal's restatement, in characters. The first prompt carried the goal in full;
/// a restatement is a reminder, so one sentence is enough.
const GOAL_RESTATEMENT_MAX_CHARS: usize = 200;

/// One short sentence restating the goal a worker is serving, as a nudge's closing line.
pub(super) fn goal_sentence(goal: &str) -> String {
	let short = short_goal(goal);
	if short.ends_with(['.', '!', '?']) {
		format!("The goal you are serving: {short}")
	} else {
		format!("The goal you are serving: {short}.")
	}
}

/// Standalone restatement said on its own every N turns of a worker run.
pub(super) fn goal_restated(goal: &str) -> String {
	format!(
		"[GOAL RESTATED — re-anchor your remaining steps to it]: {}",
		goal_sentence(goal)
	)
}

/// A goal shortened for a restatement: its first sentence, or its first 200 characters.
fn short_goal(goal: &str) -> String {
	let trimmed = goal.trim();
	if trimmed.is_empty() {
		return String::new();
	}
	let first_sentence = match trimmed.find(['.', '?', '!', '\n']) {
		Some(end) => trimmed[..end + 1].trim_end(),
		None => trimmed,
	};
	if first_sentence.chars().count() <= GOAL_RESTATEMENT_MAX_CHARS {
		first_sentence.to_string()
	} else {
		first_sentence
			.chars()
			.take(GOAL_RESTATEMENT_MAX_CHARS)
			.collect::<String>()
			.trim_end()
			.to_string()
	}
}

/// Append a notice to any pending tail notice, or install it as the pending notice.
pub(super) fn append_notice(existing: &mut Option<String>, addition: &str) {
	match existing {
		Some(text) => {
			text.push_str("\n\n");
			text.push_str(addition);
		}
		None => *existing = Some(addition.to_string()),
	}
}

/// Whether a tool result carries the swarm escalation sentinel that stops a turn.
pub(super) fn is_escalation_signal(text: &str) -> bool {
	text.starts_with(ESCALATION_SIGNAL_PREFIX)
}

/// Whether a tool result is a briefed run's report: it carries [`FINAL_MARKER`], and the run stops
/// there with the text after the marker as the report, the way an escalation stops a worker.
pub(super) fn is_final_report(text: &str) -> bool {
	text.starts_with(FINAL_MARKER)
}

/// A run stopped on [`FINAL_MARKER`]: the marker and everything after it, as the run's answer.
///
/// A hook's stop reaches the runner as a cancelled prompt whose reason carries the tool result,
/// so the marker is recovered out of that text rather than out of a successful answer.
pub fn final_report_of(raw: &str) -> Option<String> {
	raw.split_once(FINAL_MARKER).map(|(before, after)| {
		let _ = before;
		format!("{FINAL_MARKER}{after}")
	})
}
