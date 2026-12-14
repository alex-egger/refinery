use super::*;
use crate::run_state::release_task;

/// Keys no other test uses: the logs are one table for the whole process, so the tests that
/// change it keep to their own corners of it.
fn owner(n: usize) -> RunOwner {
	RunOwner::Task(5_000 + n)
}

fn call(phase: &str, text: &str, who: &RunOwner) -> Result<String, ToolExecutionError> {
	run(
		&OodaArgs {
			phase: phase.to_string(),
			text: text.to_string(),
		},
		who,
	)
}

#[test]
fn act_closes_the_loop_and_the_next_call_opens_the_next_one() {
	let who = owner(1);
	let seen = call("observe", "the gate is red", &who).unwrap();
	assert!(
		seen.contains("loop 1") && seen.contains("observe filled"),
		"{seen}"
	);
	let acted = call("act", "the lever went down", &who).unwrap();
	assert!(acted.contains("loop 1 closed"), "{acted}");
	assert!(acted.contains("observe, act filled"), "{acted}");
	let next = call("observe", "the gate is green", &who).unwrap();
	assert!(next.contains("loop 2"), "{next}");
	assert!(!next.contains("the lever"), "{next}");
}

#[test]
fn a_skipped_phase_is_noted_and_never_refused() {
	let who = owner(2);
	let said = call("decide", "go left", &who).unwrap();
	assert!(said.contains("loop 1"), "{said}");
	assert!(
		said.contains("Noted: observe, orient were never recorded this loop"),
		"{said}"
	);
	let one = call("act", "went left", &who).unwrap();
	assert!(
		one.contains("Noted: observe, orient were never recorded this loop"),
		"{one}"
	);
	assert!(one.contains("closed"), "{one}");
	// One phase missing reads differently from two.
	let single = call("orient", "in order against the goal", &who).unwrap();
	assert!(
		single.contains("Noted: observe was never recorded this loop"),
		"{single}"
	);
}

#[test]
fn a_phase_may_be_recorded_again_within_a_loop() {
	let who = owner(3);
	call("observe", "first look", &who).unwrap();
	let again = call("observe", "second look", &who).unwrap();
	assert!(
		again.contains("loop 1") && again.contains("observe filled"),
		"{again}"
	);
	assert!(!again.contains("Noted"), "{again}");
}

#[test]
fn two_agents_logs_are_isolated() {
	let first = owner(4);
	let second = owner(5);
	call("act", "first agent closed its loop at once", &first).unwrap();
	let begun = call("observe", "second agent begins", &second).unwrap();
	assert!(begun.contains("loop 1"), "{begun}");
	assert!(!begun.contains("first agent"), "{begun}");
}

#[test]
fn an_unknown_phase_or_an_empty_line_is_refused() {
	let who = owner(6);
	let said = call("sleep", "a while", &who).unwrap_err().to_string();
	assert!(said.contains("observe, orient, decide, or act"), "{said}");
	let said = call("observe", "   ", &who).unwrap_err().to_string();
	assert!(said.contains("needs the `text`"), "{said}");
}

#[test]
fn the_log_of_a_finished_task_is_dropped() {
	let who = owner(7);
	call("observe", "a phase of a task that is over", &who).unwrap();
	assert!(log_for_task(5_007).is_some());
	release_task(5_007);
	assert!(log_for_task(5_007).is_none());
	let said = call("observe", "again", &who).unwrap();
	assert!(said.contains("loop 1"), "{said}");
}
