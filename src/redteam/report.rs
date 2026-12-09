//! The report's rendering: the file `redteam/<slug>.md` is written once from it, and the card
//! the job sink shows when the work lands is drawn from the same ranking.

use crate::redteam::stance::FailedLeaf;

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
				error = crate::redteam::stance::one_line(&leaf.error),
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
mod tests;
