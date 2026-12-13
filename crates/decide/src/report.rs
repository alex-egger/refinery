//! The report a decision run writes: `decisions/<slug>.md` — the question; the options by
//! weighted total; the matrix; the register; the points and their watches; the closing line.
//! The ranking and the matrix come from the same weighing the `show` action draws, so the
//! file and the answer cannot disagree.

use crate::tool::weighing;
use refinery_memory::Decision;
use refinery_tools::workspace::resolve_workspace_path;

/// Where a decision's report is written, under the workspace.
const DIRECTORY: &str = "decisions";

/// The ranking as the answer and the file list it: the option, then its weighted total as a
/// person reads it, highest first.
pub(crate) fn ranking(decision: &Decision) -> Vec<(String, String)> {
	weighing(decision)
		.ranked
		.into_iter()
		.map(|(option, total)| (option, format!("{total:.2}")))
		.collect()
}

/// The options nobody scored a pair for, in the order `open` held them.
pub(crate) fn unscored(decision: &Decision) -> Vec<String> {
	weighing(decision).unscored
}

/// Write the report, and answer with the path as a person reads it and the Markdown as it
/// was written. The slug is made only of letters, digits and hyphens, so it can only name a
/// file inside `decisions/`.
pub(crate) fn write(
	decision: &Decision,
	shown: &str,
	failed: &[String],
) -> std::io::Result<(String, String)> {
	let relative = format!("{DIRECTORY}/{}.md", decision.slug);
	let path = resolve_workspace_path(&relative).map_err(|error| {
		std::io::Error::new(std::io::ErrorKind::InvalidInput, error.to_string())
	})?;
	if let Some(parent) = path.parent() {
		std::fs::create_dir_all(parent)?;
	}
	let markdown = markdown(decision, shown, failed);
	std::fs::write(&path, &markdown)?;
	let shown_path = path.display().to_string();
	Ok((shown_path, markdown))
}

/// A cell of a Markdown table, with its own pipes calmed.
fn cell(text: &str) -> String {
	text.replace('|', "\\|").replace('\n', " ")
}

/// The report as Markdown, with the show's text at its foot: everything the panel answered,
/// written down where the next session can read it.
pub(crate) fn markdown(decision: &Decision, shown: &str, failed: &[String]) -> String {
	let weighed = weighing(decision);
	let mut out = format!("# Decision: {}\n\n", decision.question);
	out.push_str(&format!(
		"decision #{} · slug {} · opened {} · a decision run: the draft opened it, the \
		 challenge argued each option at its weakest, the score scored every pair\n\n",
		decision.id, decision.slug, decision.opened_at
	));
	out.push_str("## The options, by weighted total\n\n");
	if weighed.ranked.is_empty() && weighed.unscored.is_empty() {
		out.push_str("No option is held.\n\n");
	}
	for (at, (option, total)) in weighed.ranked.iter().enumerate() {
		out.push_str(&format!(
			"{}. {} — {:.2} of 5.00\n",
			at + 1,
			cell(option),
			total
		));
	}
	for option in &weighed.unscored {
		out.push_str(&format!("- {} — unscored\n", cell(option)));
	}
	out.push_str(
		"\nA pair nobody scored is left out of the totals, never read as a zero.\n\n",
	);
	out.push_str("## The matrix\n\n");
	if !decision.criteria.is_empty() && !decision.options.is_empty() {
		out.push_str("| option | ");
		for (name, share) in &weighed.shares {
			out.push_str(&format!(
				"{} {}% |",
				cell(name),
				(share * 100.0).round() as i64
			));
		}
		out.push_str("\n|--------|");
		out.push_str(&"|".repeat(weighed.shares.len()));
		out.push('\n');
		for (option, cells) in &weighed.cells {
			out.push_str(&format!("| {} |", cell(option)));
			for scored in cells {
				out.push_str(&format!(" {} |", cell(scored)));
			}
			out.push('\n');
		}
	} else {
		out.push_str("No criterion is named yet, so there is nothing to weigh.\n");
	}
	out.push('\n');
	out.push_str("## The scores, each with its reason\n\n");
	if decision.scores.is_empty() {
		out.push_str("Nothing is scored yet.\n\n");
	}
	for score in &decision.scores {
		out.push_str(&format!(
			"- {} × {} {} — \"{}\"\n",
			cell(&score.option),
			cell(&score.criterion),
			score.score,
			cell(&score.reason)
		));
	}
	out.push('\n');
	out.push_str("## The register\n\n");
	if decision.risks.is_empty() {
		out.push_str("Nothing is filed yet.\n\n");
	}
	for (at, risk) in decision.risks.iter().enumerate() {
		out.push_str(&format!(
			"- R{} {} · likelihood {} · impact {} · mitigation {}\n",
			at + 1,
			cell(&risk.text),
			cell(&risk.likelihood),
			cell(&risk.impact),
			cell(&risk.mitigation)
		));
	}
	out.push('\n');
	out.push_str("## The points, and their watches\n\n");
	if decision.points.is_empty() {
		out.push_str("Nothing would reopen this decision yet.\n\n");
	}
	for (at, point) in decision.points.iter().enumerate() {
		out.push_str(&format!("- P{} {}", at + 1, cell(&point.trigger)));
		if !point.options.is_empty() {
			out.push_str(&format!(
				" · would hold: {}",
				cell(&point.options.join(", "))
			));
		}
		if point.watch.is_empty() {
			out.push_str(" · no watch\n");
		} else {
			out.push_str(&format!(" · watch {}\n", cell(&point.watch)));
		}
	}
	out.push('\n');
	if !failed.is_empty() {
		out.push_str("## What failed on the way\n\n");
		for line in failed {
			out.push_str(&format!("- {line}\n"));
		}
		out.push('\n');
	}
	out.push_str(
		"A score is an argument written down with its reason, and not a measurement.\n\n",
	);
	out.push_str("<!-- what show answered\n\n");
	out.push_str(shown.trim_end());
	out.push_str("\n-->\n");
	out
}
