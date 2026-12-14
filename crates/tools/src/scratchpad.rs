//! `scratchpad`: one caller's private working memory for its run.
//!
//! The pad sits outside the conversation, so compaction cannot drop it and a read brings it
//! back whole. It is held in memory only, bounded by a cap in characters, and it is dropped
//! when the caller's task ends. No other caller can read it or write it: the key is the
//! caller's own [`RunOwner`].

use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex};

use refinery_base::tool_impl;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;

use super::run_state::{RunOwner, caller_key};

/// The most characters a pad holds: room for a plan and the interim results beside it. A call
/// that would pass the cap is refused with the amount over, never truncated.
const MAX_PAD_CHARS: usize = 8_000;

/// Every pad of this run, by its owner. A call holds the guard only across its few lines of
/// bookkeeping, and awaits nothing under it.
static PADS: LazyLock<Mutex<BTreeMap<RunOwner, String>>> =
	LazyLock::new(|| Mutex::new(BTreeMap::new()));

/// The pads, poison and all: a call that panicked while holding the guard has left every
/// caller's pad intact, so the next one carries on.
fn pads() -> std::sync::MutexGuard<'static, BTreeMap<RunOwner, String>> {
	PADS.lock().unwrap_or_else(|error| error.into_inner())
}

/// What a call asks the pad to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
	/// Replace the whole pad.
	Write,
	/// Add to the end of the pad.
	Append,
	/// Return the whole pad.
	Read,
	/// Empty the pad.
	Clear,
}

/// The action a call names, or the four it could have named.
fn action_of(word: &str) -> Result<Action, ToolExecutionError> {
	match word.trim().to_ascii_lowercase().as_str() {
		"write" => Ok(Action::Write),
		"append" => Ok(Action::Append),
		"read" => Ok(Action::Read),
		"clear" => Ok(Action::Clear),
		_ => Err(ToolExecutionError::other(format!(
			"`{word}` is not an action of the scratchpad: write, append, read, or clear"
		))),
	}
}

#[derive(Debug, Clone, Deserialize)]
pub struct ScratchpadArgs {
	/// `write` replaces the pad, `append` adds to it, `read` returns it, `clear` empties it.
	pub action: String,
	/// The text a `write` or an `append` puts on the pad.
	#[serde(default)]
	pub text: Option<String>,
}

pub struct Scratchpad;

tool_impl! {
	Scratchpad {
		name: "scratchpad",
		args: ScratchpadArgs,
		description: "Your private working memory for this run: keep the plan and the interim results here, where compaction cannot drop them and a read brings them back whole. No other agent reads or writes your pad, and it is dropped when your task ends.",
		parameters: json!({"type":"object","properties":{
					"action":{"type":"string","enum":["write","append","read","clear"],"description":"write replaces the pad, append adds to it, read returns the whole pad, clear empties it"},
					"text":{"type":"string","description":"The text a write or an append puts on the pad"}
				},"required":["action"]}),
		call: args => {
			let owner = caller_key().ok_or_else(|| {
				ToolExecutionError::other("no session or task holds this call, so there is no pad to serve")
			})?;
			run(&args, &owner)
		},
	}
}

/// The tool's answer for one owner, so a test can bring its own key.
pub(crate) fn run(
	args: &ScratchpadArgs,
	owner: &RunOwner,
) -> Result<String, ToolExecutionError> {
	let action = action_of(&args.action)?;
	let text = args.text.as_deref().map(str::trim).unwrap_or("");
	match action {
		Action::Read => read(*owner),
		Action::Clear => {
			pads().remove(owner);
			Ok(format!(
				"scratchpad: cleared. The pad holds 0 of {MAX_PAD_CHARS} characters."
			))
		}
		Action::Write | Action::Append => {
			if text.is_empty() {
				return Err(ToolExecutionError::other(
					"scratchpad needs the `text`: what to put on the pad",
				));
			}
			let coming = text.chars().count();
			if action == Action::Write {
				if coming > MAX_PAD_CHARS {
					return Err(ToolExecutionError::other(format!(
						"a write of {coming} characters does not fit the pad: it holds {MAX_PAD_CHARS} at most, {over} over the cap",
						over = coming - MAX_PAD_CHARS
					)));
				}
				pads().insert(*owner, text.to_string());
			} else {
				let mut pads = pads();
				let pad = pads.entry(*owner).or_default();
				let total = pad.chars().count() + coming;
				if total > MAX_PAD_CHARS {
					return Err(ToolExecutionError::other(format!(
						"the append would take the pad to {total} of {MAX_PAD_CHARS} characters, {over} over the cap; write less, or `clear` the pad first",
						over = total - MAX_PAD_CHARS
					)));
				}
				pad.push_str(text);
			}
			let held = pads().get(owner).map_or(0, |pad| pad.chars().count());
			Ok(format!(
				"scratchpad: the pad holds {held} of {MAX_PAD_CHARS} characters."
			))
		}
	}
}

/// The whole pad, and how much of it is used.
fn read(owner: RunOwner) -> Result<String, ToolExecutionError> {
	match pads().get(&owner) {
		None => Ok(format!(
			"scratchpad: the pad is empty (0 of {MAX_PAD_CHARS} characters)."
		)),
		Some(pad) => {
			let held = pad.chars().count();
			Ok(format!(
				"scratchpad: {held} of {MAX_PAD_CHARS} characters:\n{pad}"
			))
		}
	}
}

/// Drop one owner's pad, when its task is over.
pub(crate) fn release(owner: RunOwner) {
	pads().remove(&owner);
}

#[cfg(test)]
mod tests;
