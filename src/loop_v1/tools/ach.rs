//! `ach`: the analysis of competing hypotheses, scored in the file.
//!
//! A question is opened with the hypotheses that could answer it. Evidence is added a row at a
//! time, and no row is written without the stored source it stands on: `source` is a citation
//! such as `[S12]`. Every cell is rated on Heuer's scale, 2 very inconsistent to -2 very
//! consistent, and `show` totals each hypothesis's inconsistencies — the lowest total leads. A
//! rating is the analyst's judgement, written down so that it can be argued with; the numbers
//! never call a hypothesis true. The method names no one a suspect on open evidence.
//!
//! One concern a file: the tool here, the arithmetic under [`score`], the laid-out matrix
//! under [`render`], the actions under [`actions`], and the tests beside them.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::loop_v1::memory::open_store;

mod actions;
mod render;
mod score;
#[cfg(test)]
mod tests;

pub(crate) use actions::ach_in;
pub(crate) use render::{diagnostics, layout, totals_line};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AchArgs {
	/// `open`: a matrix over a question. `evidence`: a row that cites a stored source. `rate`: a
	/// cell's rating. `show`: the matrix with its totals.
	pub action: String,
	/// For `open`: the question the hypotheses compete over.
	pub question: Option<String>,
	/// For `open`: the hypotheses, two to eight, one line each.
	pub hypotheses: Option<Vec<String>>,
	/// The matrix's number, as `open` named it. `show` takes the latest when it is left out.
	pub matrix: Option<i64>,
	/// For `evidence`: what the source says, in one line.
	pub text: Option<String>,
	/// For `evidence`: the citation the row stands on, as `[S12]`. No row is written without one.
	pub source: Option<String>,
	/// For `rate`: the evidence row's number in the matrix.
	pub evidence: Option<i64>,
	/// For `rate`: the hypothesis's number in the matrix.
	pub hypothesis: Option<i64>,
	/// For `rate`: -2 very consistent, -1 consistent, 0 neutral, 1 inconsistent, 2 very
	/// inconsistent.
	pub score: Option<i64>,
	/// For `rate`: why the cell reads as it does, so the judgement can be argued with.
	pub note: Option<String>,
}

pub struct Ach;

impl Tool for Ach {
	const NAME: &'static str = "ach";
	type Error = ToolExecutionError;
	type Args = AchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Analysis of competing hypotheses: open a matrix over a question, add evidence rows that \
		 each cite a stored source, rate every cell from -2 very consistent to +2 very \
		 inconsistent, and show totals each hypothesis's inconsistencies — the lowest total \
		 leads, and a rating is the analyst's judgement, written down to be argued with, never a \
		 verdict that a hypothesis is true. The method names no one a suspect on open evidence."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["action"],"properties":{
			"action":{"type":"string","description":"open, evidence, rate or show"},
			"question":{"type":"string","description":"For open: the question the hypotheses compete over"},
			"hypotheses":{"type":"array","items":{"type":"string"},"description":"For open: two to eight hypotheses, one line each"},
			"matrix":{"type":"integer","description":"The matrix's number, as open named it; show takes the latest when omitted"},
			"text":{"type":"string","description":"For evidence: what the source says, in one line"},
			"source":{"type":"string","description":"For evidence: the citation the row stands on, as [S12] — no row is written without one"},
			"evidence":{"type":"integer","description":"For rate: the evidence row's number in the matrix"},
			"hypothesis":{"type":"integer","description":"For rate: the hypothesis's number in the matrix"},
			"score":{"type":"integer","description":"For rate: -2 very consistent to 2 very inconsistent, 0 neutral"},
			"note":{"type":"string","description":"For rate: why the cell reads as it does"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		ach_in(&args, By::Model, open_store()).await
	}
}

/// Who wrote a rating: the model, through the tool; you, through `/ach rate`, which overrides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum By {
	Model,
	User,
}

impl By {
	/// The word the file keeps.
	pub(crate) fn word(self) -> &'static str {
		match self {
			Self::Model => "model",
			Self::User => "user",
		}
	}

	/// Who the answer says set it.
	fn said(self) -> &'static str {
		match self {
			Self::Model => "set by the model",
			Self::User => "set by you",
		}
	}
}
