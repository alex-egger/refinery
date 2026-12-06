//! `/decide`: a decision run as one background job — three briefed leaves over the `decide`
//! tool, then `show`, then the report written to `decisions/<slug>.md`.
//!
//! The draft opens the decision and names the criteria; if it fails, the job fails with one
//! sentence. The challenge argues each option at its weakest criterion and files the risks
//! and the decision points; the score scores every pair; the two run at the same time, each
//! needing only the draft. A leaf that fails is named in the
//! report and the rest goes on: a decision half-argued is still written down, with the hole
//! named.
//!
//! One concern a file: the seam here — the leaves under [`leaves`], the report under
//! [`report`], the slug under [`slug`], and the tests beside them.

mod leaves;
mod report;
pub(crate) mod slug;
#[cfg(test)]
#[allow(
	clippy::await_holding_lock,
	reason = "every test takes its turn with the one installed file"
)]
mod tests;
pub(crate) mod tool;

use std::sync::Arc;

use crate::loop_v1::{
	decide::tool::{DecideArgs, decide_in},
	memory::{Decision, Store, closed_reason, open_store},
};

pub(crate) use leaves::{LeafRunner, RealLeaves};

/// The job `/decide <question>` runs: three leaves, then `show`, then the report. The answer
/// is the path and the ranking, one line an option; a leaf that failed is named in it.
pub(crate) async fn run_job<R: LeafRunner>(
	question: &str,
	runner: &R,
) -> Result<String, String> {
	let Some(store) = open_store() else {
		return Err(format!(
			"decide weighs its decisions in the memory file, and none is open: {}",
			closed_reason()
		));
	};
	let question = question.trim();
	// The draft first: it opens the decision, and nothing stands without it.
	let drafted = draft_leaf(question, runner, &store).await?;
	// The challenge and the score need only the draft, so they run at the same time.
	let (challenge, score) = futures::join!(
		runner.run_leaf(leaves::challenge(&drafted)),
		runner.run_leaf(leaves::score(&drafted))
	);
	let mut failed = Vec::new();
	for (leaf, outcome) in [("challenge", challenge), ("score", score)] {
		if let Err(error) = outcome {
			failed.push(format!("the {leaf} leaf failed: {error}"));
		}
	}
	// The decision is read again: the challenge and the score wrote into it.
	let decision = store
		.decide_decision(drafted.id)
		.await
		.map_err(|error| format!("the decision could not be read: {error}"))?
		.ok_or_else(|| format!("decision #{} is gone from the file", drafted.id))?;
	let shown = decide_in(
		&DecideArgs {
			action: "show".to_string(),
			decision: Some(decision.id),
			..DecideArgs::default()
		},
		Some(Arc::clone(&store)),
	)
	.await
	.map_err(|error| format!("the decision could not be shown: {error}"))?;
	let (path, _markdown) = report::write(&decision, &shown, &failed)
		.map_err(|error| format!("the report could not be written: {error}"))?;
	let mut out = format!("{path} written · the ranking:\n");
	for (at, (option, total)) in report::ranking(&decision).iter().enumerate() {
		out.push_str(&format!("  {}. {option} {total} of 5.00\n", at + 1));
	}
	for option in report::unscored(&decision) {
		out.push_str(&format!("  · {option} · unscored\n"));
	}
	for line in &failed {
		out.push_str(line);
		out.push('\n');
	}
	Ok(out)
}

/// Run the draft leaf and find the decision it opened. The job fails with one sentence when
/// the leaf fails or opens nothing: without the draft there is nothing to challenge or score.
async fn draft_leaf<R: LeafRunner>(
	question: &str,
	runner: &R,
	store: &Arc<Store>,
) -> Result<Decision, String> {
	runner
		.run_leaf(leaves::draft(question))
		.await
		.map_err(|error| format!("the draft leaf failed: {error}"))?;
	store
		.decision_by_question(question)
		.await
		.map_err(|error| format!("the decision could not be read: {error}"))?
		.ok_or_else(|| {
			format!("the draft leaf opened no decision for \"{question}\": nothing is kept")
		})
}
