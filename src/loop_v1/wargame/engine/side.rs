//! A side's run: the run the machine asks the runner for, the typed tool the run ends
//! itself with, and the real runner behind it — a briefed run under the caller's scope.

use std::borrow::Cow;

use rig::tool::RegisteredTool;

use crate::loop_v1::{
	budget::SubagentRunLimits,
	dotenv::Env,
	model::ModelSpec,
	swarm::delegate::{Brief, run_briefed},
};

/// What a run hands the machine when it comes back. The move itself travels by its slot; this
/// carries what the run cost, and what ended it when no move was filed.
#[derive(Debug, Clone, Default)]
pub(crate) struct SideOutcome {
	pub(crate) cost_usd: f64,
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

/// One run the machine or the after-action leaf asks the runner for.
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
				EndTool::Move { tool }
				| EndTool::Analysis { tool }
				| EndTool::Rule { tool } => vec![tool],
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
