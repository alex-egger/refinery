//! The three leaves — draft, challenge and score — each a briefed run that works on the
//! decision through the `decide` tool, and the seam that lets the tests run the job without
//! a model, as the wargame's machine does with its sides.

use std::{borrow::Cow, future::Future};

use rig::tool::RegisteredTool;

use crate::tool::Decide;
use refinery_base::Error;
use refinery_base::ModelSpec;
use refinery_base::dotenv::Env;
use refinery_base::error::Context as _;
use refinery_base::{SwarmConfig, swarm_config_snapshot};
use refinery_budget::SubagentRunLimits;
use refinery_memory::Decision;
use refinery_swarm::delegate::{Brief, run_briefed};

/// The reading tools a leaf argues with: the workspace, the kept sources, the library and
/// the web. The `decide` tool rides beside them, as the wargame's `make_move` does.
pub(crate) const LEAF_TOOLS: &[&str] = &[
	"read_directory",
	"read_file",
	"file_outline",
	"code_context",
	"grep",
	"pdf_read",
	"csv_profile",
	"xlsx_read",
	"source_search",
	"source_open",
	"library_search",
	"web_search",
	"web_fetch",
	"docs_search",
];

/// The limits of a specialist: thirty turns, a token cap, and a dollar.
pub(crate) const LEAF_LIMITS: SubagentRunLimits = SubagentRunLimits {
	max_turns: 30,
	max_tokens: Some(250_000),
	max_cost_usd: Some(1.0),
};

/// One leaf's run: its label in the ledger and `/usage`, and the brief's words.
pub struct LeafRun {
	/// `decide-draft`, `decide-challenge` or `decide-score`.
	pub(crate) label: Cow<'static, str>,
	pub(crate) instructions: String,
	pub(crate) prompt: String,
}

/// How a leaf is run. The real runner is a briefed run on the swarm's worker model; the tests
/// put a fake in its place, which writes into the store through the same `decide` actions a
/// real leaf would call.
pub trait LeafRunner: Send + Sync + 'static {
	fn run_leaf(&self, run: LeafRun) -> impl Future<Output = Result<String, Error>> + Send;
}

/// The runner a real decision runs on: each leaf is a briefed run under the caller's session
/// scope, so a tool that asks still asks. Every leaf of a decision is an atomic leaf, so they
/// run on the swarm's worker model.
pub struct RealLeaves;

/// The model every leaf of a decision runs on: the swarm's `worker_model`, as any atomic
/// leaf. Pure, so the choice is checked without a provider.
pub(super) fn leaf_model(config: &SwarmConfig) -> Option<ModelSpec> {
	Some(config.worker_model.clone())
}

impl LeafRunner for RealLeaves {
	async fn run_leaf(&self, run: LeafRun) -> Result<String, Error> {
		let env = Env::new().context("env error")?;
		let brief = Brief {
			label: run.label,
			instructions: run.instructions,
			prompt: run.prompt,
			extra_tools: vec![RegisteredTool::from_tool(Decide)],
			tools: LEAF_TOOLS.iter().map(|name| Cow::Borrowed(*name)).collect(),
			model: leaf_model(&swarm_config_snapshot()),
			limits: LEAF_LIMITS,
		};
		let report = run_briefed(brief, &env).await;
		let said = report.final_report.unwrap_or(report.output);
		let trimmed = said.trim();
		if trimmed.is_empty() {
			return Err("the run ended without a word".into());
		}
		Ok(trimmed.to_string())
	}
}

/// The options a decision prompt lists, as the leaves are handed them.
fn listed(options: &[String]) -> String {
	options.join(", ")
}

/// The draft: open the decision, name the criteria with their weights, and return the
/// question in a paragraph — what would count for and against each option.
pub(crate) fn draft(question: &str) -> LeafRun {
	LeafRun {
		label: Cow::Borrowed("decide-draft"),
		instructions:
			"You are the draft leaf of a decision run. Work on the decision through \
		   the `decide` tool.\n\
		   First open it: action `open`, with the question exactly as it is handed to you and \
		   the options the choice really has, two to eight, one line each.\n\
		   Then name every criterion the choice really turns on: action `criterion`, one line \
		   each, with a positive weight that says how much of the choice it is. Weights need \
		   not sum to anything in particular.\n\
		   End your run with one paragraph and no lists: what would count for and against each \
		   option. The totals and the risks are not your job."
				.to_string(),
		prompt: format!("The decision to draft: \"{question}\"."),
	}
}

/// The challenge: argue each option at its weakest criterion, file the risks with their
/// likelihood, impact and mitigation, then the decision points, each with a `watch` when a
/// query can be run for it.
pub(crate) fn challenge(decision: &Decision) -> LeafRun {
	LeafRun {
		label: Cow::Borrowed("decide-challenge"),
		instructions: "You are the challenge leaf of a decision run. The decision is already \
		   open with its options and its criteria. Work on it through the `decide` tool.\n\
		   Argue each option at its weakest criterion — where it would fail first — and file \
		   what you find: action `risk`, one line a risk, each with its likelihood, its \
		   impact and its mitigation.\n\
		   Then record what would reopen the decision: action `decision_point`, the trigger \
		   in one line, the options it would then hold, and `watch` true only when a search \
		   query can be run for the trigger.\n\
		   Do not score anything: the score leaf does that. End your run with one sentence \
		   that names the risk you would weigh heaviest."
			.to_string(),
		prompt: format!(
			"The decision to challenge: \"{}\" (decision #{}). Its options: {}. Its criteria: \
			 {}.",
			decision.question,
			decision.id,
			listed(&decision.options),
			decision
				.criteria
				.iter()
				.map(|criterion| criterion.name.as_str())
				.collect::<Vec<_>>()
				.join(", ")
		),
	}
}

/// The score: every option against every criterion, 1 to 5, each with its reason, then the
/// totals in one line.
pub(crate) fn score(decision: &Decision) -> LeafRun {
	LeafRun {
		label: Cow::Borrowed("decide-score"),
		instructions:
			"You are the score leaf of a decision run. The decision is already open \
		   with its options and its criteria. Work on it through the `decide` tool.\n\
		   Score every option against every criterion: action `score`, the option, the \
		   criterion, a score of 1 to 5, and the reason. A score is never taken without its \
		   reason, and no pair is left out.\n\
		   Do not open criteria and do not file risks: that is done. End your run with one \
		   line: which option leads and by how much."
				.to_string(),
		prompt: format!(
			"The decision to score: \"{}\" (decision #{}). Its options: {}. Its criteria: {}.",
			decision.question,
			decision.id,
			listed(&decision.options),
			decision
				.criteria
				.iter()
				.map(|criterion| criterion.name.as_str())
				.collect::<Vec<_>>()
				.join(", ")
		),
	}
}
