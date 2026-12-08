//! A side's run: the run the machine asks the runner for, the typed tool the run ends
//! itself with, and the real runner behind it — a briefed run under the caller's scope.
//!
//! Every leaf of a game — a side, the after-action, the white cell — is a `SideRun` with the
//! same tools and the same limits, and differs in its label, its instructions, its prompt and
//! the tool it ends itself with. [`SideRun::leaf`] builds that shape once.

use std::borrow::Cow;

use rig::tool::RegisteredTool;

use crate::{
	budget::SubagentRunLimits,
	dotenv::Env,
	model::ModelSpec,
	swarm::delegate::{Brief, run_briefed},
	wargame::{briefing::SIDE_TOOLS, text::first_line_cut},
};

/// What one run of a game spent. The dollars are what a priced provider reported; the tokens
/// are what any provider counted, and the cached ones are those its prompt cache served. A
/// model on this machine prices nothing, so a game on bare metal is bounded by its tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Spend {
	pub(crate) cost_usd: f64,
	pub(crate) tokens: u64,
	pub(crate) cached_tokens: u64,
}

/// What a run hands the machine when it comes back. The move itself travels by its slot; this
/// carries what the run spent, and what ended it when no move was filed.
#[derive(Debug, Clone, Default)]
pub(crate) struct SideOutcome {
	pub(crate) spend: Spend,
	pub(crate) note: String,
}

/// How a run ends itself: the typed tool the model calls. The caller holds its own clone of the
/// tool's slot beside the run, so the machine reads there what the model filed; a fake runner
/// ends its run the way the model would, by calling the tool.
#[derive(Clone)]
pub(crate) enum EndTool {
	/// A side's turn: the tool is `make_move`, and the run ends when the move is filed.
	Move { tool: RegisteredTool },
	/// The after-action leaf: the tool is `write_analysis`, and the run ends when it is written.
	Analysis { tool: RegisteredTool },
	/// The white cell's `rule`: one ruling a call, and the run ends when the table is whole.
	Rule { tool: RegisteredTool },
}

/// What every leaf of a game runs under: a side's pace and a leaf's reading. A run that argues
/// this long is not playing a move. A leaf's own cost and token caps are set by the caller,
/// because only the machine knows what the game's caps have left.
pub(crate) const LEAF_LIMITS: SubagentRunLimits = SubagentRunLimits {
	max_turns: super::SIDE_MAX_TURNS,
	max_tokens: Some(super::SIDE_MAX_TOKENS),
	max_cost_usd: None,
};

/// How much of a run's output the note carries, when a run ended without filing anything.
const NOTE_MAX: usize = 160;

/// One run the machine, the after-action leaf or the white cell asks the runner for.
#[derive(Clone)]
pub(crate) struct SideRun {
	/// The ledger label, as `blue` or `analyst`.
	pub(crate) label: Cow<'static, str>,
	pub(crate) instructions: String,
	pub(crate) prompt: String,
	pub(crate) model: Option<ModelSpec>,
	pub(crate) limits: SubagentRunLimits,
	/// The named native tools the run may call, besides its ending tool.
	pub(crate) tools: Vec<Cow<'static, str>>,
	pub(crate) end_tool: EndTool,
}

impl SideRun {
	/// A leaf's run: the label the ledger records it under, its instructions, the prompt it is
	/// handed, and the typed tool it ends itself with. Every leaf reads with the same tools and
	/// runs under the same limits; the builders below narrow those.
	pub(crate) fn leaf(
		label: impl Into<Cow<'static, str>>,
		instructions: String,
		prompt: String,
		end_tool: EndTool,
	) -> Self {
		Self {
			label: label.into(),
			instructions,
			prompt,
			model: None,
			limits: LEAF_LIMITS,
			tools: SIDE_TOOLS.iter().map(|name| Cow::Borrowed(*name)).collect(),
			end_tool,
		}
	}

	/// Run this leaf on a model of its own, when the scenario names one for the side.
	pub(crate) fn with_model(mut self, model: Option<ModelSpec>) -> Self {
		self.model = model;
		self
	}

	/// Bound what this leaf may spend. A leaf of a capped game is never left unbounded: the
	/// machine hands the cap's remainder, divided so the turn as a whole cannot pass it.
	pub(crate) fn with_cost_cap(mut self, cap: Option<f64>) -> Self {
		self.limits.max_cost_usd = cap;
		self
	}

	/// Bound what this leaf may read and write, in tokens: the same division of the game's token
	/// cap. A leaf's own ceiling still stands, so a game cap wider than a leaf narrows to the
	/// leaf's, and a game with no token cap leaves every leaf at its own.
	pub(crate) fn with_token_cap(mut self, cap: Option<u64>) -> Self {
		if let Some(cap) = cap {
			self.limits.max_tokens = Some(cap.min(super::SIDE_MAX_TOKENS));
		}
		self
	}
}

/// How a side's turn is run. The machine calls this; the real runner is a briefed run, and the
/// tests put a fake in its place.
pub(crate) trait SideRunner: Send + Sync + 'static {
	fn run_side(&self, run: SideRun) -> impl Future<Output = SideOutcome> + Send;
}

/// The model a leaf of a game runs on: the one the scenario named for it, or else the one this
/// environment is configured for. A leaf never falls back to the swarm's lead model: a game
/// played on a server of your own would reach for a hosted model no leaf of it named, and the
/// server would refuse a model it does not serve.
pub(crate) fn leaf_model(named: Option<ModelSpec>, env: &Env) -> Option<ModelSpec> {
	named.or_else(|| Some(env.model.clone()))
}

/// The runner a real game runs on: each side is a briefed run under the caller's session scope.
pub(crate) struct RealRunner {
	pub(crate) env: Env,
}

impl SideRunner for RealRunner {
	async fn run_side(&self, run: SideRun) -> SideOutcome {
		let brief = Brief {
			label: run.label,
			instructions: run.instructions,
			prompt: run.prompt,
			tools: run.tools,
			extra_tools: match run.end_tool {
				EndTool::Move { tool }
				| EndTool::Analysis { tool }
				| EndTool::Rule { tool } => vec![tool],
			},
			model: leaf_model(run.model, &self.env),
			limits: run.limits,
		};
		let report = run_briefed(brief, &self.env).await;
		let note = match report.final_report {
			// The run ended itself the way it was told to; the slot has what it filed.
			Some(_) => String::new(),
			None => first_line_cut(&report.output, NOTE_MAX),
		};
		SideOutcome {
			spend: Spend {
				cost_usd: report.cost_usd,
				tokens: report.tokens_used,
				cached_tokens: report.cached_tokens,
			},
			note,
		}
	}
}
