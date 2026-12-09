use super::*;

fn failed(stance: &'static str, label: &'static str, error: &str) -> FailedLeaf {
	FailedLeaf {
		name: stance,
		label,
		error: error.to_string(),
	}
}

const BODY: &str = "\
## The critiques, ranked

### 1. The rollout assumes a key that no one holds
- the assumptions (`redteam-assumptions`): the schedule names it.

### 2. One supplier feeds every line
- the adversary (`redteam-adversary`): the filings name them.

### 3. The second order arms the neighbours
### 4. The steelman holds until the budget year turns
### 5. The checklist answers none of the failure modes
### 6. The sixth critique would not fit the card

## What to change first
- name the key's owner.

## Sources
- the plan itself.
";

#[test]
fn the_report_holds_its_sections_in_order_and_ends_on_the_line() {
	let report = render_report(
		"the drone plan",
		"The target is the file `plan.md` in this workspace, read as it stands.",
		BODY,
		&[],
	);
	let mut lines = report.lines();
	assert_eq!(lines.next(), Some("# Red team: the drone plan"));
	assert!(
		report.contains("The target is the file `plan.md` in this workspace"),
		"{report}"
	);
	assert!(report.contains("## The critiques, ranked"));
	assert!(report.contains("## What to change first"));
	assert!(report.contains("## Sources"));
	assert!(!report.contains("The leaves that did not finish"));
	assert_eq!(
		report.lines().next_back(),
		Some(LAST_LINE),
		"the report ends on the argument-not-finding line"
	);
}

#[test]
fn a_failed_leaf_is_named_by_its_stance_and_its_error_in_one_line() {
	let report = render_report(
		"the drone plan",
		"The target is the text as it was given.",
		BODY,
		&[failed(
			"the effects",
			"redteam-effects",
			"subagent execution failed: provider refused\nsecond line of nothing",
		)],
	);
	assert!(
		report.contains(
			"- the effects (`redteam-effects`): subagent execution failed: provider refused\n"
		),
		"the error is one line: {report}"
	);
	assert!(
		report.lines().next_back() == Some(LAST_LINE),
		"the naming sits before the last line"
	);
}

#[test]
fn the_top_claims_read_back_from_the_ranked_lines() {
	let top = top_critique_lines(BODY, TOP_CRITIQUES);
	assert_eq!(top.len(), TOP_CRITIQUES, "{top:?}");
	assert_eq!(top[0], "The rollout assumes a key that no one holds");
	assert_eq!(top[4], "The checklist answers none of the failure modes");
}

#[test]
fn a_body_that_reads_back_nothing_stands_its_head_in() {
	let top = top_critique_lines("plain prose\n\nsecond line", 3);
	assert_eq!(top, ["plain prose", "second line"]);
	assert!(top_critique_lines("", 5).is_empty());
}

#[test]
fn the_card_shows_the_path_then_five_claims_one_a_line() {
	let top = top_critique_lines(BODY, TOP_CRITIQUES);
	let output = job_output("the-drone-plan", &top);
	assert_eq!(
		output,
		"report: redteam/the-drone-plan.md\n\
			 1. The rollout assumes a key that no one holds\n\
			 2. One supplier feeds every line\n\
			 3. The second order arms the neighbours\n\
			 4. The steelman holds until the budget year turns\n\
			 5. The checklist answers none of the failure modes"
	);
}

#[test]
fn the_command_commits_one_line_while_the_leaves_are_at_work() {
	assert_eq!(
		start_line("the drone plan", "the-drone-plan"),
		"a red team of the drone plan: four leaves at work, the report will go to \
			 redteam/the-drone-plan.md"
	);
}
