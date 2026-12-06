//! A side's run: the run the machine asks the runner for, the typed tool the run ends
//! itself with, and the real runner behind it — a briefed run under the caller's scope.

use std::borrow::Cow;

use rig::tool::RegisteredTool;

use crate::loop_v1::wargame::tools::{AnalysisSlot, MoveSlot, RulingSlot};
use crate::loop_v1::{
	budget::SubagentRunLimits,
	dotenv::Env,
	model::ModelSpec,
	tools::delegate::{Brief, run_briefed},
};

/// What a run hands the machine when it comes back. The move itself travels by its slot; this
/// carries what the run cost, and what ended it when no move was filed.
#[derive(Debug, Clone, Default)]
pub(crate) struct SideOutcome {
	pub(crate) cost_usd: f64,
	pub(crate) note: String,
}

/// How a run ends itself: the typed tool the model calls, and the slot the machine reads beside
/// it. The tool is the model's way in; the slot is the machine's way to read, and how a fake
/// runner files a move without a model in the loop.
#[derive(Clone)]
pub(crate) enum EndTool {
	Move {
		tool: RegisteredTool,
		slot: MoveSlot,
	},
	Analysis {
		tool: RegisteredTool,
		slot: AnalysisSlot,
	},
	/// The white cell's `rule`: one ruling a call, and the run ends when the table is whole.
	Rule {
		tool: RegisteredTool,
		slot: RulingSlot,
	},
	/// The run ends in prose: its output is the report.
	None,
}

/// One run the machine or the after-action leaf asks the runner for.
#[derive(Clone)]
pub(crate) struct SideRun {
	/// The ledger label, as `blue` or `analyst`.
	pub(crate) label: Cow<'static, str>,
	/// The game turn the run is in, for the record.
	pub(crate) turn: usize,
	pub(crate) instructions: String,
	pub(crate) prompt: String,
	pub(crate) model: Option<ModelSpec>,
	pub(crate) limits: SubagentRunLimits,
	/// The named native tools the run may call, besides its ending tool.
	pub(crate) tools: Vec<Cow<'static, str>>,
	pub(crate) end_tool: EndTool,
}

/// How a side's turn is run. The machine calls this; the real runner is a briefed run, and the
/// tests put a fake in its place.
pub(crate) trait SideRunner: Send + Sync + 'static {
	fn run_side(&self, run: SideRun) -> impl Future<Output = SideOutcome> + Send;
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
				EndTool::Move { tool, .. }
				| EndTool::Analysis { tool, .. }
				| EndTool::Rule { tool, .. } => vec![tool],
				EndTool::None => Vec::new(),
			},
			model: run.model,
			limits: run.limits,
		};
		let report = run_briefed(brief, &self.env).await;
		let note = match report.final_report {
			// The run ended itself the way it was told to; the slot has what it filed.
			Some(_) => String::new(),
			None => first_words(&report.output),
		};
		SideOutcome {
			cost_usd: report.cost_usd,
			note,
		}
	}
}

/// The first sentence or so of a run's output, for the note that says why no move was filed.
fn first_words(text: &str) -> String {
	let line = text
		.lines()
		.find(|line| !line.trim().is_empty())
		.unwrap_or("");
	let mut cut: String = line.trim().chars().take(160).collect();
	if line.trim().chars().count() > 160 {
		cut.push('…');
	}
	cut
}
