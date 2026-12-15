//! `ooda`: one caller's loop log for its run.
//!
//! Each call names a phase - observe, orient, decide, act - and one line on what happened.
//! `act` closes the loop, and the next call opens the next one; a phase recorded while an
//! earlier one of its loop is empty is noted in the answer, never refused, because a tool
//! must not trap a worker. This is a protocol log, not a private pad: the description tells
//! the caller its lead can read it, and [`log_for_task`] answers a task number for the
//! steering tools. No tool reads it yet.

use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex};

use refinery_base::tool_impl;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;

use super::run_state::{RunOwner, caller_key};

/// The phases of a loop, in the order a loop asks for them.
const PHASES: [Phase; 4] = [Phase::Observe, Phase::Orient, Phase::Decide, Phase::Act];

/// One phase of the loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
	/// Look at what is here and what changed.
	Observe,
	/// Put what was seen in order against the goal.
	Orient,
	/// Pick one line of action.
	Decide,
	/// Take the line picked, and close the loop.
	Act,
}

impl Phase {
	/// The phase a call names, or the four it could have named.
	fn parse(word: &str) -> Option<Self> {
		match word.trim().to_ascii_lowercase().as_str() {
			"observe" => Some(Self::Observe),
			"orient" => Some(Self::Orient),
			"decide" => Some(Self::Decide),
			"act" => Some(Self::Act),
			_ => None,
		}
	}

	/// Its place in the loop.
	fn index(self) -> usize {
		match self {
			Self::Observe => 0,
			Self::Orient => 1,
			Self::Decide => 2,
			Self::Act => 3,
		}
	}

	fn name(self) -> &'static str {
		match self {
			Self::Observe => "observe",
			Self::Orient => "orient",
			Self::Decide => "decide",
			Self::Act => "act",
		}
	}

	/// The one sentence on what the next phase asks, said in every answer.
	fn next_asks(self) -> &'static str {
		match self {
			Self::Observe => "orient asks: put what you saw in order against the goal",
			Self::Orient => "decide asks: pick one line of action",
			Self::Decide => "act asks: take the line you picked, and close the loop",
			// `act` closed its loop, so the next one opens with a look.
			Self::Act => "observe asks: look again at what your act changed",
		}
	}
}

/// One caller's loop: its number, and the line recorded in each phase so far.
#[derive(Debug, Default)]
struct LoopState {
	number: usize,
	lines: [Option<String>; 4],
}

impl LoopState {
	/// The names of the phases this loop holds lines for.
	fn filled(&self) -> Vec<&'static str> {
		PHASES
			.iter()
			.filter(|phase| self.lines[phase.index()].is_some())
			.map(|phase| phase.name())
			.collect()
	}
}

/// Every loop log of this run, by its owner. A call holds the guard only across its few lines
/// of bookkeeping, and awaits nothing under it.
static LOOPS: LazyLock<Mutex<BTreeMap<RunOwner, LoopState>>> =
	LazyLock::new(|| Mutex::new(BTreeMap::new()));

/// The logs, poison and all: a call that panicked while holding the guard has left every
/// caller's log intact, so the next one carries on.
fn loops() -> std::sync::MutexGuard<'static, BTreeMap<RunOwner, LoopState>> {
	LOOPS.lock().unwrap_or_else(|error| error.into_inner())
}

#[derive(Debug, Clone, Deserialize)]
pub struct OodaArgs {
	/// The phase the step you just took was in: observe, orient, decide, or act.
	pub phase: String,
	/// One line on what happened in that phase.
	pub text: String,
}

pub struct Ooda;

tool_impl! {
	Ooda {
		name: "ooda",
		args: OodaArgs,
		description: "Your loop log: after each step of your run, record the phase it was - observe, orient, decide or act - with one line on what happened. `act` closes the loop, and the next call opens the next one. Your lead can read this log to see where you are; a phase taken out of order is noted, never refused.",
		parameters: json!({"type":"object","properties":{
					"phase":{"type":"string","enum":["observe","orient","decide","act"],"description":"The phase the step you just took was in"},
					"text":{"type":"string","description":"One line on what happened in that phase"}
				},"required":["phase","text"]}),
		call: args => {
			let owner = caller_key().ok_or_else(|| {
				ToolExecutionError::other("no session or task holds this call, so there is no loop to log into")
			})?;
			run(&args, &owner)
		},
	}
}

/// The tool's answer for one owner, so a test can bring its own key, and so another crate's
/// test can name a phase or two before it reads a status back.
pub fn run(args: &OodaArgs, owner: &RunOwner) -> Result<String, ToolExecutionError> {
	let phase = Phase::parse(&args.phase).ok_or_else(|| {
		ToolExecutionError::other(format!(
			"`{}` is not a phase of the loop: observe, orient, decide, or act",
			args.phase
		))
	})?;
	let line = args.text.trim();
	if line.is_empty() {
		return Err(ToolExecutionError::other(
			"ooda needs the `text`: one line on what happened in the phase",
		));
	}
	let mut loops = loops();
	let open = loops.entry(*owner).or_insert_with(|| LoopState {
		number: 1,
		lines: Default::default(),
	});
	// A phase may be said again within a loop: the new line replaces the old one.
	open.lines[phase.index()] = Some(line.to_string());
	let filled = open.filled().join(", ");
	let skipped: Vec<&'static str> = PHASES[..phase.index()]
		.iter()
		.filter(|earlier| open.lines[earlier.index()].is_none())
		.map(|earlier| earlier.name())
		.collect();
	let note = if skipped.is_empty() {
		String::new()
	} else {
		format!(
			" Noted: {} {} never recorded this loop.",
			skipped.join(", "),
			if skipped.len() == 1 { "was" } else { "were" }
		)
	};
	if phase == Phase::Act {
		let number = open.number;
		open.number += 1;
		open.lines = Default::default();
		return Ok(format!(
			"ooda: loop {number} closed ({filled} filled).{note} Next, {}",
			Phase::Act.next_asks()
		));
	}
	Ok(format!(
		"ooda: loop {}, {filled} filled.{note} Next, {}",
		open.number,
		phase.next_asks()
	))
}

/// The loop log of one task, for the steering tools: where the worker is, in one line.
/// `None` for a task that never logged a phase.
pub fn log_for_task(task_id: usize) -> Option<String> {
	let loops = loops();
	let open = loops.get(&RunOwner::Task(task_id))?;
	let mut filled = open.filled().join(", ");
	if filled.is_empty() {
		filled = "nothing yet".to_string();
	}
	Some(format!(
		"task #{task_id}: loop {} holds {filled}",
		open.number
	))
}

/// Drop one owner's log, when its task is over.
pub(crate) fn release(owner: RunOwner) {
	loops().remove(&owner);
}

#[cfg(test)]
mod tests;
