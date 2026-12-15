//! The five runs: four stances argued in parallel on the swarm's worker model, then the
//! synthesis that ranks what comes back on the lead — and the seam the tests put a fake in
//! place of, as the wargame does for its sides.

use std::{borrow::Cow, future::Future};

use futures::future::join_all;

use refinery_base::Error;
use refinery_base::ModelSpec;
use refinery_base::dotenv::Env;
use refinery_base::{SwarmConfig, swarm_config_snapshot};
use refinery_budget::SubagentRunLimits;
use refinery_swarm::delegate::{Brief, run_briefed};

use super::{
	report::{TOP_CRITIQUES, job_output, render_report, top_critique_lines},
	stance::{
		Critique, FailedLeaf, LEAF_MAX_COST_USD, LEAF_MAX_TOKENS, LEAF_MAX_TURNS, STANCES,
		leaf_brief, one_line, synthesis_brief,
	},
	target::Target,
};

/// Which model answers a leaf of the red team. A stance is an atomic leaf — one target, one
/// argument, read-only — and runs on the swarm's worker model, as a `research` worker does.
/// The synthesis ranks what the stances argued, and stays on the lead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeafModel {
	Worker,
	Lead,
}

/// A run one leaf is asked for: who it is, what it is handed, what it may spend, and which
/// model answers it.
pub struct LeafRun {
	pub(crate) label: Cow<'static, str>,
	pub(crate) instructions: String,
	pub(crate) prompt: String,
	pub(crate) tools: Vec<Cow<'static, str>>,
	pub(crate) limits: SubagentRunLimits,
	pub(crate) model: LeafModel,
}

/// What a leaf's run came back with: the critique, or the sentence it failed with, and what
/// the run is recorded as having cost either way.
#[derive(Debug, Clone)]
pub struct LeafOutcome {
	pub(crate) body: Result<String, Error>,
	pub(crate) cost_usd: f64,
}

/// How a leaf's run is made. The real runner is a briefed run; a test puts a fake in its
/// place, and no test of this module ever reaches a model.
pub trait LeafRunner: Send + Sync + 'static {
	fn run_leaf(&self, run: LeafRun) -> impl Future<Output = LeafOutcome> + Send;
}

/// The runner a real red team runs on: every leaf is a briefed run under the caller's scope.
pub struct RealLeaves {
	pub env: Env,
}

impl LeafRunner for RealLeaves {
	async fn run_leaf(&self, run: LeafRun) -> LeafOutcome {
		let brief = Brief {
			label: run.label,
			instructions: run.instructions,
			prompt: run.prompt,
			extra_tools: Vec::new(),
			tools: run.tools,
			model: brief_model(run.model, &swarm_config_snapshot()),
			limits: run.limits,
		};
		let report = run_briefed(brief, &self.env).await;
		LeafOutcome {
			body: leaf_outcome(report.output),
			cost_usd: report.cost_usd.max(0.0),
		}
	}
}

/// What a briefed run's output means for a leaf. `run_briefed` answers a run that did not
/// finish with one of three sentences, and everything else is the critique itself: the leaf
/// has no ending tool, so its final prose is the report.
fn leaf_outcome(output: String) -> Result<String, Error> {
	if output == "the run was cancelled"
		|| output.starts_with("subagent execution failed: ")
		|| output.starts_with("briefed run failed to join: ")
	{
		Err(output.into())
	} else {
		Ok(output)
	}
}

/// The job that lands as one card: the report written once from it, and the card the TUI
/// shows. What the five runs spent is said by the failure sentences, and `/usage` holds the
/// ledger of every run that finished.
#[derive(Debug)]
pub struct RedteamOutcome {
	/// The whole markdown of `redteam/<slug>.md`, as the file is written once.
	pub markdown: String,
	/// What the job sink's card shows: the report's path, then the ranked claims.
	pub output: String,
}

/// A critique leaves the job needing a ranking, so three stances at least must finish: fewer
/// argue from one method, and a ranking of two is a coin toss.
const MIN_CRITIQUES: usize = 3;

/// Run the red team: the four stances in parallel, then the synthesis over what came back.
/// A stance that fails is named in the report and the synthesis goes on; fewer than three
/// critiques, or a synthesis that fails, fail the job with one sentence that says what was
/// spent.
pub async fn run_redteam<R: LeafRunner>(
	target: &Target,
	runner: R,
) -> Result<RedteamOutcome, Error> {
	let name = target.name().to_string();
	let briefs: Vec<LeafRun> = STANCES
		.iter()
		.map(|stance| leaf_run(leaf_brief(stance, target), LeafModel::Worker))
		.collect();
	let outcomes = join_all(briefs.into_iter().map(|run| runner.run_leaf(run))).await;
	let mut spent_usd = 0.0;
	let mut critiques = Vec::new();
	let mut failed = Vec::new();
	for (stance, outcome) in STANCES.iter().zip(outcomes) {
		spent_usd += outcome.cost_usd;
		match outcome.body {
			Ok(body) => critiques.push(Critique {
				name: stance.name,
				label: stance.label,
				body,
			}),
			Err(error) => failed.push(FailedLeaf {
				name: stance.name,
				label: stance.label,
				error: error.to_string(),
			}),
		}
	}
	if critiques.len() < MIN_CRITIQUES {
		return Err(format!(
			"the red team of \"{name}\" stopped: {} of the four leaves finished, and \
			 ${spent:.2} of the four leaves' ${cap:.2} cap was spent",
			critiques.len(),
			spent = spent_usd,
			cap = LEAF_MAX_COST_USD * STANCES.len() as f64,
		)
		.into());
	}

	let synthesis = runner
		.run_leaf(leaf_run(
			synthesis_brief(target, &critiques, &failed),
			LeafModel::Lead,
		))
		.await;
	let spent_with_synthesis = spent_usd + synthesis.cost_usd;
	let body = synthesis.body.map_err(|error| {
		format!(
			"the red team of \"{name}\" stopped at the synthesis: {one}; ${spent:.2} was spent",
			one = one_line(&error.to_string()),
			spent = spent_with_synthesis,
		)
	})?;

	let markdown = render_report(&name, &target.paragraph(), &body, &failed);
	let ranked = top_critique_lines(&body, TOP_CRITIQUES);
	let output = job_output(target.slug(), &ranked);
	Ok(RedteamOutcome { markdown, output })
}

/// A brief from the stances into a run, with a specialist's limits, on the model that leaf
/// argues on.
fn leaf_run(brief: super::stance::LeafBrief, model: LeafModel) -> LeafRun {
	LeafRun {
		label: brief.label,
		instructions: brief.instructions,
		prompt: brief.prompt,
		tools: brief.tools,
		limits: SubagentRunLimits {
			max_turns: LEAF_MAX_TURNS,
			max_tokens: Some(LEAF_MAX_TOKENS),
			max_cost_usd: Some(LEAF_MAX_COST_USD),
		},
		model,
	}
}

/// The model a leaf's brief names: the swarm's `worker_model` for a stance, and none for the
/// synthesis, which is the briefed run's own lead model. Pure, so the choice is checked
/// without a provider.
pub(super) fn brief_model(model: LeafModel, config: &SwarmConfig) -> Option<ModelSpec> {
	match model {
		LeafModel::Worker => Some(config.worker_model.clone()),
		LeafModel::Lead => None,
	}
}
