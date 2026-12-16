use super::*;

/// A source that was told nothing says nothing: no subagent out, none to list, no tab waiting.
#[test]
fn a_terminal_told_nothing_shows_nothing() {
	let nothing = Nothing;
	assert_eq!(nothing.subagents_running(), 0);
	assert!(nothing.subagents().is_empty());
	assert_eq!(nothing.waiting_in(7), None);
}

// What the rows a source gives become on the screen is `render::live::subagent_lines`, tested
// there with rows of its own: the source is installed once for a process, so a second one cannot
// be given to a test.
