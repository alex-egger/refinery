//! `spc_chart`: a control chart for one numeric column of a workspace CSV or TSV.
//!
//! The limits are three sigma of the file's own variation: from the moving range when each row is
//! a point, and from the ranges of subgroups when a column groups the rows. A point beyond a
//! limit, a run of eight on one side of the centre line and a trend of six are listed. A signal
//! is a reason to look for a cause, not a verdict, and the answer says so.
//!
//! One concern a file, under this one: `series`, the column read, and `limits`, `signals` and
//! `picture`, with the tool and the answer here.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	data::{delimiter_from, sniff_delimiter},
	workspace::{
		MAX_TOOL_FILE_BYTES, display_relative, read_bounded_utf8, resolve_workspace_path,
	},
};

mod limits;
mod picture;
mod series;
mod signals;

#[cfg(test)]
mod tests;

use limits::Limits;
use picture::{digits, draw, shown};
use series::series;
use signals::signals;

/// The most rows one chart reads.
const MAX_ROWS: usize = 100_000;
/// The picture is this many columns wide, at most.
const WIDTH: usize = 60;
/// Rows between the two limits, with one beyond each for the points that cross them.
const BETWEEN: usize = 7;
/// The room to the left of the picture, for its labels.
const LABEL: usize = 12;
/// A run this long on one side of the centre line is a signal.
const RUN: usize = 8;
/// A trend of this many points is a signal.
const TREND: usize = 6;
/// Fewer points than this make rough limits.
const FEW: usize = 20;
#[derive(Debug, Clone, Deserialize)]
pub struct SpcChartArgs {
	pub file: String,
	/// The numeric column to chart. The first numeric one when omitted.
	#[serde(default)]
	pub column: Option<String>,
	/// A column that groups the rows into subgroups: consecutive rows with one value are one
	/// subgroup. Without it, each row is a point.
	#[serde(default)]
	pub subgroup: Option<String>,
	/// `,`, `tab`, `;` or `|`. Sniffed when omitted.
	#[serde(default)]
	pub delimiter: Option<String>,
}

pub struct SpcChart;

impl Tool for SpcChart {
	const NAME: &'static str = "spc_chart";
	type Error = ToolExecutionError;
	type Args = SpcChartArgs;
	type Output = String;

	fn description(&self) -> String {
		"A control chart for one numeric column of a workspace CSV or TSV: the centre line, the three-sigma limits from the file's own variation, a picture of the points, and the signals, which are points beyond the limits, runs of eight on one side and trends of six. With `subgroup`, consecutive rows are charted as subgroup means and ranges."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["file"],"properties":{
			"file":{"type":"string","description":"Workspace-relative CSV or TSV path (8 MiB at most)"},
			"column":{"type":"string","description":"The numeric column to chart; the first numeric one when omitted"},
			"subgroup":{"type":"string","description":"A column that groups consecutive rows into subgroups; without it each row is a point"},
			"delimiter":{"type":"string","enum":[",","tab",";","|"],"description":"Sniffed when omitted"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let path = resolve_workspace_path(&args.file)?;
		if !path.is_file() {
			return Err(ToolExecutionError::other(format!(
				"'{}' is not a file",
				display_relative(&path)
			)));
		}
		let text = read_bounded_utf8(&path, MAX_TOOL_FILE_BYTES)?;
		let delimiter = match &args.delimiter {
			Some(raw) => delimiter_from(raw)?,
			None => sniff_delimiter(&text),
		};
		chart(
			&text,
			delimiter,
			args.column
				.as_deref()
				.map(str::trim)
				.filter(|c| !c.is_empty()),
			args.subgroup
				.as_deref()
				.map(str::trim)
				.filter(|c| !c.is_empty()),
			&display_relative(&path),
		)
	}
}
fn counted(count: usize, one: &str, many: &str) -> String {
	match count {
		0 => format!("no {one}"),
		1 => format!("one {one}"),
		_ => format!("{count} {many}"),
	}
}

/// A count as a note in brackets, or nothing at zero.
fn note(count: usize, one: &str, many: &str) -> String {
	match count {
		0 => String::new(),
		1 => format!(" ({count} {one})"),
		_ => format!(" ({count} {many})"),
	}
}

/// The chart of a CSV's column, as text.
fn chart(
	text: &str,
	delimiter: char,
	column: Option<&str>,
	subgroup: Option<&str>,
	file: &str,
) -> Result<String, ToolExecutionError> {
	let series = series(text, delimiter, column, subgroup)?;
	let limits = Limits::of(&series);
	let digits = digits(limits.sigma);
	let count = series.values.len();
	let kind = if series.sizes.is_some() {
		"subgroup means"
	} else {
		"individuals"
	};
	let mut out = format!(
		"spc_chart: file={file} column={}{} points={count} {kind}{}{}{}\n",
		series.column,
		series
			.by
			.as_deref()
			.map(|by| format!(" subgroup={by}"))
			.unwrap_or_default(),
		note(series.skipped, "row left out", "rows left out"),
		note(
			series.singles,
			"subgroup of one row left out",
			"subgroups of one row left out"
		),
		if series.cut {
			format!(" (the first {MAX_ROWS} rows)")
		} else {
			String::new()
		}
	);
	let (upper, lower) = limits.points[0];
	out.push_str(&format!(
		"centre line {} · upper limit {} · lower limit {} · sigma {}, from the {}{}{}\n",
		shown(limits.centre, digits),
		shown(upper, digits),
		shown(lower, digits),
		shown(limits.sigma, digits),
		if series.sizes.is_some() {
			"mean range of the subgroups"
		} else {
			"mean moving range"
		},
		limits
			.size
			.map(|size| format!(" at a size of {size}"))
			.unwrap_or_default(),
		if limits.unequal {
			"; the sizes differ, and each point has the limits of its own size"
		} else {
			""
		}
	));
	if limits.sigma > 0.0 {
		for line in draw(&series, &limits, digits) {
			out.push_str(&line);
			out.push('\n');
		}
	} else {
		out.push_str(
			"every point is one value: the centre line and the limits are the same number\n",
		);
	}
	let (beyond, runs, trends, wide) = signals(&series, &limits, digits);
	out.push_str(&format!(
		"signals: {} · {} · {}\n",
		counted(
			beyond.len(),
			"point beyond the limits",
			"points beyond the limits"
		),
		counted(runs.len(), "run of eight", "runs of eight"),
		counted(trends.len(), "trend of six", "trends of six")
	));
	for line in beyond.iter().chain(&runs).chain(&trends) {
		out.push_str(&format!("  {line}\n"));
	}
	let first = limits.ranges.iter().flatten().next();
	if let Some(&(lower, upper)) = first {
		out.push_str(&format!(
			"range chart: centre {} · upper limit {} · lower limit {}: {}\n",
			shown(limits.range_centre, digits),
			shown(upper, digits),
			shown(lower, digits),
			counted(wide.len(), "point beyond", "points beyond")
		));
		for line in &wide {
			out.push_str(&format!("  {line}\n"));
		}
	}
	out.push_str(
		"a signal is a reason to look for a cause, not a verdict. The limits are three sigma of this \
		 file's own variation, so a process that has shifted makes its own limits wider",
	);
	if count < FEW {
		out.push_str(&format!(
			"; {count} points are few, and limits from fewer than {FEW} are rough"
		));
	}
	out.push_str(
		". No capability index is given: one needs limits that hold and a specification.\n",
	);
	Ok(out)
}
