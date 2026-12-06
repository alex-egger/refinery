//! The report's rendering: the file `redteam/<slug>.md` is written once from it, and the card
//! the job sink shows when the work lands is drawn from the same ranking.

use crate::loop_v1::redteam::stance::FailedLeaf;

/// The report's last line, on every report whatever the critiques said.
pub(crate) const LAST_LINE: &str = "A critique is an argument, not a finding.";

/// How many of the highest-ranked critiques the card carries.
pub(crate) const TOP_CRITIQUES: usize = 5;

/// The whole report: the title and the target paragraph written here, the ranking as the
/// synthesis wrote it, the stances that did not finish named, and the argument-not-finding
/// line last.
pub(crate) fn render_report(
	title: &str,
	target_paragraph: &str,
	synthesis_body: &str,
	failed: &[FailedLeaf],
) -> String {
	let mut out = format!(
		"# Red team: {title}\n\n{target_paragraph}\n\n{}\n",
		synthesis_body.trim()
	);
	if !failed.is_empty() {
		out.push_str("\n## The leaves that did not finish\n");
		for leaf in failed {
			out.push_str(&format!(
				"- {name} (`{label}`): {error}\n",
				name = leaf.name,
				label = leaf.label,
				error = crate::loop_v1::redteam::stance::one_line(&leaf.error),
			));
		}
	}
	out.push_str(&format!("\n{LAST_LINE}\n"));
	out
}

/// The ranked critiques' claims, strongest first, as the synthesis wrote them: the
/// `### <rank>. <claim>` lines of its ranked section. When none read back, the head of the
/// body stands in, so the card is never only a path.
pub(crate) fn top_critique_lines(synthesis_body: &str, max: usize) -> Vec<String> {
	let mut out = Vec::new();
	for line in synthesis_body.lines() {
		let Some(rest) = line.trim().strip_prefix("### ") else {
			continue;
		};
		let Some((rank, claim)) = rest.split_once('.') else {
			continue;
		};
		let rank = rank.trim();
		if rank.is_empty() || !rank.chars().all(|c| c.is_ascii_digit()) {
			continue;
		}
		let claim = claim.trim();
		if claim.is_empty() {
			continue;
		}
		out.push(claim.to_string());
		if out.len() == max {
			break;
		}
	}
	if out.is_empty() {
		out = synthesis_body
			.lines()
			.map(str::trim)
			.filter(|line| !line.is_empty())
			.take(max)
			.map(str::to_string)
			.collect();
	}
	out
}

/// What the TUI's card shows when the job lands: the path of the report, then the ranked
/// claims, one line each.
pub(crate) fn job_output(slug: &str, ranked: &[String]) -> String {
	let mut out = format!("report: redteam/{slug}.md");
	for (at, claim) in ranked.iter().enumerate() {
		out.push_str(&format!("\n{}. {}", at + 1, claim));
	}
	out
}

/// The one line the command commits while the leaves are at work: the target, that four
/// stances argue, and where the report will go.
pub(crate) fn start_line(name: &str, slug: &str) -> String {
	format!(
		"a red team of {name}: four leaves at work, the report will go to redteam/{slug}.md"
	)
}

#[cfg(test)]
mod tests {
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
}
