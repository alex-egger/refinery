//! A side's run: the run the machine asks the runner for, the typed tool the run ends
//! itself with, and the real runner behind it — a briefed run under the caller's scope.
//!
//! Every leaf of a game — a side, the after-action, the white cell — is a `SideRun` with the
//! same tools and the same limits, and differs in its label, its instructions, its prompt and
//! the tool it ends itself with. [`SideRun::leaf`] builds that shape once.

use std::borrow::Cow;

use rig::tool::{RegisteredTool, ToolContext};

use crate::{
	budget::SubagentRunLimits,
	dotenv::{Env, Provider},
	model::ModelSpec,
	swarm::delegate::{Brief, run_briefed},
	wargame::{briefing::SIDE_TOOLS, text::first_line_cut, tools::move_call_in_text},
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
/// carries what the run spent, what ended it when no move was filed, and whether a move it did
/// file came from a call the run wrote as text rather than from the tool.
#[derive(Debug, Clone, Default)]
pub(crate) struct SideOutcome {
	pub(crate) spend: Spend,
	pub(crate) note: String,
	/// True when [`file_text_move`] filed the move: the model wrote the whole call instead of
	/// calling the tool. The machine plays the move either way; the gate reads this to say what
	/// a model does, so a model that never calls a tool is not passed off as one that does.
	/// Nothing in a game reads it, so it is allowed to stand unread outside the tests.
	#[cfg_attr(not(test), allow(dead_code))]
	pub(crate) wrote_move_as_text: bool,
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

/// The tools that send a request off this machine. A leaf of a game answered by the model on
/// this machine is mounted without them: what a side is handed carries the scenario and its own
/// private brief, and a search or a fetch would carry both to whoever answers it.
const NETWORK_TOOLS: &[&str] = &["web_search", "web_fetch"];

/// The model a leaf of a game runs on: the one the scenario named for it, or else the one this
/// game was configured for. A leaf never falls back to the swarm's lead model: a game played
/// on a server of your own would reach for a hosted model no leaf of it named, and the server
/// would refuse a model it does not serve.
///
/// A game answered by the model on this machine refuses a leaf that names anything else. That
/// server answers with the one model it serves whatever a leaf asks for, so a side that believed
/// it argued on a hosted model would be arguing on this machine's.
pub(crate) fn leaf_model(
	named: Option<ModelSpec>,
	env: &Env,
) -> Result<Option<ModelSpec>, String> {
	match named {
		Some(spec) if env.provider == Provider::Local && spec != ModelSpec::Local => {
			Err(format!(
				"this game runs on the model on this machine and a leaf named `{spec}`: a game \
			 that must not leave this machine cannot reach a hosted model"
			))
		}
		named => Ok(named.or_else(|| Some(env.model.clone()))),
	}
}

/// The tools a leaf of this game may call. A game answered by the model on this machine runs
/// without the tools that fetch from the network.
pub(crate) fn tools_for(env: &Env, tools: Vec<Cow<'static, str>>) -> Vec<Cow<'static, str>> {
	if env.provider != Provider::Local {
		return tools;
	}
	tools
		.into_iter()
		.filter(|name| !NETWORK_TOOLS.contains(&name.as_ref()))
		.collect()
}

/// File the move a run wrote as text instead of calling the tool, and say whether one was
/// filed.
///
/// A model that answers with the whole `make_move` call in prose meant the move, and a turn lost
/// to that is not a turn the side chose to sit out. Only a whole call counts; the tool itself
/// rules on the arguments and refuses a second move, so a run that already filed is left as it
/// is. The other leaves' tools are not read this way: only a side's move is one call a turn.
pub(crate) async fn file_text_move(tool: &RegisteredTool, text: &str) -> bool {
	let Some(arguments) = move_call_in_text(text) else {
		return false;
	};
	let mut ctx = ToolContext::default();
	!tool.execute(arguments, &mut ctx).await.is_error()
}

/// The runner a real game runs on: each side is a briefed run under the caller's session scope.
pub(crate) struct RealRunner {
	pub(crate) env: Env,
}

impl SideRunner for RealRunner {
	async fn run_side(&self, run: SideRun) -> SideOutcome {
		// A leaf that names a model this game cannot reach is refused here, before anything is
		// sent: the refusal is the outcome, and no request is made.
		let model = match leaf_model(run.model, &self.env) {
			Ok(model) => model,
			Err(why) => {
				return SideOutcome {
					note: first_line_cut(&why, NOTE_MAX),
					..SideOutcome::default()
				};
			}
		};
		// The ending tool is kept beside the run, so a call the model wrote as text can still be
		// filed through the tool the run was given.
		let end_tool = run.end_tool.clone();
		let brief = Brief {
			label: run.label,
			instructions: run.instructions,
			prompt: run.prompt,
			tools: tools_for(&self.env, run.tools),
			extra_tools: match run.end_tool {
				EndTool::Move { tool }
				| EndTool::Analysis { tool }
				| EndTool::Rule { tool } => vec![tool],
			},
			model,
			limits: run.limits,
		};
		let report = run_briefed(brief, &self.env).await;
		let note = match report.final_report {
			// The run ended itself the way it was told to; the slot has what it filed.
			Some(_) => String::new(),
			None => first_line_cut(&report.output, NOTE_MAX),
		};
		// A side's turn ends in the move, and one the model wrote out whole is the call it meant.
		let mut wrote_move_as_text = false;
		if let EndTool::Move { tool } = &end_tool {
			wrote_move_as_text = file_text_move(tool, &report.output).await;
		}
		SideOutcome {
			spend: Spend {
				cost_usd: report.cost_usd,
				tokens: report.tokens_used,
				cached_tokens: report.cached_tokens,
			},
			note,
			wrote_move_as_text,
		}
	}
}
