//! `spc_chart`: a control chart for one numeric column of a workspace CSV or TSV.
//!
//! The limits are three sigma of the file's own variation: from the moving range when each row is
//! a point, and from the ranges of subgroups when a column groups the rows. A point beyond a
//! limit, a run of eight on one side of the centre line and a trend of six are listed. A signal
//! is a reason to look for a cause, not a verdict, and the answer says so.

use std::cmp::Ordering;

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	data::{NULL_WORDS, delimiter_from, header_names, sniff_delimiter},
	workspace::{
		MAX_TOOL_FILE_BYTES, display_relative, read_bounded_utf8, resolve_workspace_path,
	},
};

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
/// The largest subgroup the constants are tabulated for here.
const LARGEST: usize = 25;

// The constants of the charts, by subgroup size: index 0 is a subgroup of two.
/// The limits of the means, in units of the mean range.
const A2: [f64; LARGEST - 1] = [
	1.880, 1.023, 0.729, 0.577, 0.483, 0.419, 0.373, 0.337, 0.308, 0.285, 0.266, 0.249, 0.235,
	0.223, 0.212, 0.203, 0.194, 0.187, 0.180, 0.173, 0.167, 0.162, 0.157, 0.153,
];
/// The mean range of a subgroup, in units of sigma.
const D2: [f64; LARGEST - 1] = [
	1.128, 1.693, 2.059, 2.326, 2.534, 2.704, 2.847, 2.970, 3.078, 3.173, 3.258, 3.336, 3.407,
	3.472, 3.532, 3.588, 3.640, 3.689, 3.735, 3.778, 3.819, 3.858, 3.895, 3.931,
];
/// The range chart's lower limit, in units of the mean range.
const D3: [f64; LARGEST - 1] = [
	0.0, 0.0, 0.0, 0.0, 0.0, 0.076, 0.136, 0.184, 0.223, 0.256, 0.283, 0.307, 0.328, 0.347,
	0.363, 0.378, 0.391, 0.403, 0.415, 0.425, 0.434, 0.443, 0.451, 0.459,
];
/// The range chart's upper limit, in units of the mean range.
const D4: [f64; LARGEST - 1] = [
	3.267, 2.574, 2.282, 2.114, 2.004, 1.924, 1.864, 1.816, 1.777, 1.744, 1.716, 1.692, 1.671,
	1.652, 1.634, 1.618, 1.604, 1.591, 1.580, 1.570, 1.561, 1.552, 1.544, 1.536,
];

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

// ---------------------------------------------------------------------------------------
// Reading the column
// ---------------------------------------------------------------------------------------

/// What is charted.
struct Series {
	/// The column's name as the header gives it.
	column: String,
	/// The column the rows are grouped by, when they are.
	by: Option<String>,
	/// Each point: a measurement, or the mean of a subgroup.
	values: Vec<f64>,
	/// The file's row of each point, the header not counted. A subgroup's is its first row.
	rows: Vec<usize>,
	/// Each subgroup's last row, when the rows are grouped.
	ends: Option<Vec<usize>>,
	/// Each subgroup's label, when the rows are grouped.
	labels: Option<Vec<String>>,
	/// The rows in each subgroup, when the rows are grouped.
	sizes: Option<Vec<usize>>,
	/// The range beside each point: a subgroup's range, or the moving range up to it. The first
	/// point has none.
	ranges: Vec<Option<f64>>,
	/// Rows left out for holding nothing numeric, or no subgroup.
	skipped: usize,
	/// Subgroups left out for holding a single row, which has no range.
	singles: usize,
	/// The file was cut at this tool's limit.
	cut: bool,
}

/// A cell as a number, when it is one. An empty cell and a word for missing are none.
fn number(cell: &str) -> Option<f64> {
	let cell = cell.trim();
	if cell.is_empty()
		|| (cell.len() <= 5 && NULL_WORDS.contains(&cell.to_ascii_lowercase().as_str()))
	{
		return None;
	}
	cell.parse::<f64>().ok().filter(|value| value.is_finite())
}

/// The file's records, the header first, read to this tool's limit.
fn records(
	text: &str,
	delimiter: char,
) -> Result<(Vec<csv::StringRecord>, bool), ToolExecutionError> {
	let mut reader = csv::ReaderBuilder::new()
		.has_headers(false)
		.flexible(true)
		.delimiter(delimiter as u8)
		.from_reader(text.as_bytes());
	let mut records: Vec<csv::StringRecord> = Vec::new();
	for (index, record) in reader.records().enumerate() {
		let record = record.map_err(|error| {
			ToolExecutionError::other(format!("malformed CSV at row {}: {error}", index + 1))
		})?;
		// The header and the first MAX_ROWS rows are kept; a row more only says the file was cut.
		if records.len() > MAX_ROWS {
			return Ok((records, true));
		}
		records.push(record);
	}
	Ok((records, false))
}

/// The first column that is a number in every row where it holds anything.
fn numeric_column(records: &[csv::StringRecord]) -> Option<usize> {
	(0..records[0].len()).find(|at| {
		let mut any = false;
		for record in &records[1..] {
			let Some(cell) = record.get(*at) else {
				continue;
			};
			match number(cell) {
				Some(_) => any = true,
				None if !cell.trim().is_empty() => return false,
				None => {}
			}
		}
		any
	})
}

/// The column to chart and the column that groups the rows: by name, or by default.
fn columns(
	records: &[csv::StringRecord],
	column: Option<&str>,
	subgroup: Option<&str>,
) -> Result<(usize, Option<usize>), ToolExecutionError> {
	let names = header_names(&records[0]);
	let find = |wanted: &str| {
		names
			.iter()
			.position(|name| name.eq_ignore_ascii_case(wanted))
			.or_else(|| {
				names
					.iter()
					.position(|name| name.to_ascii_lowercase().contains(wanted))
			})
	};
	let at = match column {
		Some(wanted) => find(wanted).ok_or_else(|| {
			ToolExecutionError::other(format!(
				"no column named {:?} in this file; its columns are {}",
				wanted,
				names.join(", ")
			))
		})?,
		None => numeric_column(records).ok_or_else(|| {
			ToolExecutionError::other(
				"no column of this file is a number in every row; name one in `column`",
			)
		})?,
	};
	let group = match subgroup {
		Some(wanted) => Some(find(wanted).ok_or_else(|| {
			ToolExecutionError::other(format!(
				"no column named {:?} to group by; its columns are {}",
				wanted,
				names.join(", ")
			))
		})?),
		None => None,
	};
	Ok((at, group))
}

/// The subgroup that ended: its mean and range are one point. One of a single row has no range,
/// and is counted and left out.
fn close(points: &mut Series, held: &[f64], open: &mut Option<(usize, String)>) {
	let Some((row, label)) = open.take() else {
		return;
	};
	if held.len() < 2 {
		points.singles += 1;
		return;
	}
	let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
	for value in held {
		low = low.min(*value);
		high = high.max(*value);
	}
	points.values.push(mean(held));
	points.ranges.push(Some(high - low));
	points.rows.push(row);
	points
		.ends
		.as_mut()
		.expect("grouped rows end")
		.push(row + held.len() - 1);
	points
		.labels
		.as_mut()
		.expect("grouped rows have labels")
		.push(label);
	points
		.sizes
		.as_mut()
		.expect("grouped rows have sizes")
		.push(held.len());
}

/// The column of a file as points, in the file's order. Each row is a point unless `subgroup`
/// names a column: then each run of consecutive rows with one value in it is a subgroup, and its
/// point is the subgroup's mean, with its range beside it.
fn series(
	text: &str,
	delimiter: char,
	column: Option<&str>,
	subgroup: Option<&str>,
) -> Result<Series, ToolExecutionError> {
	let (records, cut) = records(text, delimiter)?;
	if records.len() < 2 || records[0].is_empty() {
		return Err(ToolExecutionError::other(
			"the file is empty; there is nothing to chart",
		));
	}
	let (at, group) = columns(&records, column, subgroup)?;
	let names = header_names(&records[0]);
	let mut points = Series {
		column: names[at].clone(),
		by: group.map(|group| names[group].clone()),
		values: Vec::new(),
		rows: Vec::new(),
		ends: group.map(|_| Vec::new()),
		labels: group.map(|_| Vec::new()),
		sizes: group.map(|_| Vec::new()),
		ranges: Vec::new(),
		skipped: 0,
		singles: 0,
		cut,
	};
	let cell = |record: &csv::StringRecord, at: usize| record.get(at).and_then(number);
	match group {
		None => {
			for (row, record) in records.iter().enumerate().skip(1) {
				// A row with nothing numeric is left out; the moving range joins what is kept.
				let Some(value) = cell(record, at) else {
					points.skipped += 1;
					continue;
				};
				points
					.ranges
					.push(points.values.last().map(|before| (value - before).abs()));
				points.values.push(value);
				points.rows.push(row);
			}
		}
		Some(group) => {
			let mut held: Vec<f64> = Vec::new();
			let mut open: Option<(usize, String)> = None;
			for (row, record) in records.iter().enumerate().skip(1) {
				let value = cell(record, at);
				let label = record.get(group).map_or("", str::trim);
				// A row that holds nothing numeric, or no subgroup, is left out and closes what
				// was open.
				if value.is_none() || label.is_empty() {
					close(&mut points, &held, &mut open);
					held.clear();
					points.skipped += 1;
					continue;
				}
				if open.as_ref().is_none_or(|(_, name)| name.as_str() != label) {
					// A new run of one value begins.
					close(&mut points, &held, &mut open);
					held.clear();
					open = Some((row, label.chars().take(32).collect()));
				}
				held.push(value.expect("a number, as tested above"));
			}
			close(&mut points, &held, &mut open);
		}
	}
	if points.values.len() < 2 {
		return Err(ToolExecutionError::other(format!(
			"a chart needs at least two points, and column {:?} of this file holds {}",
			points.column,
			points.values.len()
		)));
	}
	Ok(points)
}

// ---------------------------------------------------------------------------------------
// The limits
// ---------------------------------------------------------------------------------------

/// The lines of a chart, as this file's own variation gives them.
struct Limits {
	centre: f64,
	/// Three sigma.
	sigma: f64,
	/// Each point's upper and lower limit.
	points: Vec<(f64, f64)>,
	/// The mean range, and each point's range chart limits, lower and upper. A point with no
	/// range has none.
	range_centre: f64,
	ranges: Vec<Option<(f64, f64)>>,
	/// The size the constants were taken at, when the rows are grouped.
	size: Option<usize>,
	/// The subgroups are not all one size, and each point's limits are its own.
	unequal: bool,
}

fn mean(values: &[f64]) -> f64 {
	if values.is_empty() {
		0.0
	} else {
		values.iter().sum::<f64>() / values.len() as f64
	}
}

/// The row of the constants for a subgroup of `size`, taken as two or [`LARGEST`] beyond those.
/// The first row is a subgroup of two.
fn at(size: usize) -> usize {
	size.clamp(2, LARGEST) - 2
}

impl Limits {
	fn of(series: &Series) -> Self {
		let centre = mean(&series.values);
		let ranges: Vec<f64> = series.ranges.iter().flatten().copied().collect();
		let mean_range = mean(&ranges);
		// The size the constants are read at is the mean of the subgroups', rounded.
		let size = series.sizes.as_ref().map(|sizes| {
			mean(&sizes.iter().map(|&size| size as f64).collect::<Vec<_>>()).round() as usize
		});
		let sigma = mean_range / D2[at(size.unwrap_or(2))];
		let (points, chart) = match series.sizes.as_ref() {
			None => {
				let spread = 3.0 * sigma;
				(
					vec![(centre + spread, centre - spread); series.values.len()],
					series
						.ranges
						.iter()
						.map(|range| range.map(|_| (0.0, D4[0] * mean_range)))
						.collect(),
				)
			}
			Some(sizes) => (
				sizes
					.iter()
					.map(|&size| {
						let spread = A2[at(size)] * mean_range;
						(centre + spread, centre - spread)
					})
					.collect(),
				sizes
					.iter()
					.map(|&size| Some((D3[at(size)] * mean_range, D4[at(size)] * mean_range)))
					.collect(),
			),
		};
		Self {
			centre,
			sigma,
			points,
			range_centre: mean_range,
			ranges: chart,
			unequal: series
				.sizes
				.as_ref()
				.is_some_and(|sizes| sizes.iter().any(|&size| size != sizes[0])),
			size,
		}
	}
}

// ---------------------------------------------------------------------------------------
// The signals
// ---------------------------------------------------------------------------------------

/// The side of a value another is on: 1 above, -1 below, 0 on it.
fn side(value: f64, other: f64) -> i8 {
	match value.partial_cmp(&other) {
		Some(Ordering::Greater) => 1,
		Some(Ordering::Less) => -1,
		_ => 0,
	}
}

/// The streaks of `long` or more in `steps`, each as the index where it began and the last where
/// it held, and its direction. A streak holds while `steps` keeps to one side of zero.
fn streaks(
	count: usize,
	long: usize,
	steps: impl Fn(usize) -> i8,
) -> Vec<(usize, usize, bool)> {
	let mut found: Vec<(usize, usize, bool)> = Vec::new();
	let mut way = 0i8;
	let mut since = 0usize;
	for index in 0..count {
		let here = steps(index);
		if here == 0 || here != way {
			since = index;
		}
		way = here;
		if way != 0 && index - since + 1 == long {
			found.push((since, index, way > 0));
		} else if let Some(last) = found.last_mut()
			&& last.0 == since
			&& last.1 + 1 == index
		{
			last.1 = index;
		}
	}
	found
}

/// Where a point is, as text.
fn place(series: &Series, at: usize) -> String {
	match (series.labels.as_ref(), series.ends.as_ref()) {
		(Some(labels), Some(ends)) => {
			let (first, last) = (series.rows[at], ends[at]);
			format!(
				"subgroup {} ({}, {})",
				at + 1,
				if first == last {
					format!("row {first}")
				} else {
					format!("rows {first}–{last}")
				},
				labels[at]
			)
		}
		_ => format!("point {} (row {})", at + 1, series.rows[at]),
	}
}

/// The signals of a chart: points beyond the limits, runs on one side, trends, and the points of
/// the range chart beyond its limits.
fn signals(
	series: &Series,
	limits: &Limits,
	digits: usize,
) -> (Vec<String>, Vec<String>, Vec<String>, Vec<String>) {
	let (mut beyond, mut runs, mut trends, mut wide) =
		(Vec::new(), Vec::new(), Vec::new(), Vec::new());
	for (at, &value) in series.values.iter().enumerate() {
		let (upper, lower) = limits.points[at];
		if value > upper {
			beyond.push(format!(
				"{}: {}, above the upper limit {}",
				place(series, at),
				shown(value, digits),
				shown(upper, digits)
			));
		} else if value < lower {
			beyond.push(format!(
				"{}: {}, below the lower limit {}",
				place(series, at),
				shown(value, digits),
				shown(lower, digits)
			));
		}
	}
	let count = series.values.len();
	for (from, to, above) in streaks(count, RUN, |at| side(series.values[at], limits.centre)) {
		runs.push(format!(
			"{} in a row on the {} side of the centre line: {} to {}",
			to - from + 1,
			if above { "upper" } else { "lower" },
			place(series, from),
			place(series, to)
		));
	}
	// A trend is read from each step, so the streak begins one point before its first step.
	for (from, to, rising) in streaks(count, TREND - 1, |at| {
		if at == 0 {
			0
		} else {
			side(series.values[at], series.values[at - 1])
		}
	}) {
		trends.push(format!(
			"{} in a row, {}: {} to {}",
			to - from + 2,
			if rising { "rising" } else { "falling" },
			place(series, from - 1),
			place(series, to)
		));
	}
	for (at, (range, chart)) in series.ranges.iter().zip(&limits.ranges).enumerate() {
		let (Some(range), Some((lower, upper))) = (*range, *chart) else {
			continue;
		};
		if range > upper {
			wide.push(format!(
				"{}: range {}, above the upper limit {}",
				place(series, at),
				shown(range, digits),
				shown(upper, digits)
			));
		} else if range < lower {
			wide.push(format!(
				"{}: range {}, below the lower limit {}",
				place(series, at),
				shown(range, digits),
				shown(lower, digits)
			));
		}
	}
	(beyond, runs, trends, wide)
}

// ---------------------------------------------------------------------------------------
// The picture
// ---------------------------------------------------------------------------------------

/// The digits that tell the limits apart: two beyond the digits of sigma.
fn digits(spread: f64) -> usize {
	if spread.is_nan() || spread <= 0.0 {
		return 2;
	}
	(2.0 - spread.log10().floor()).clamp(0.0, 5.0) as usize
}

fn shown(value: f64, digits: usize) -> String {
	format!("{value:.digits$}")
}

/// The chart as a picture: the limits ruled, each point a dot, a column of points a bar, and a
/// mark in the margin for a point beyond a limit. Its labels take [`LABEL`] columns, a space, a
/// tick and a space before the first point.
fn draw(series: &Series, limits: &Limits, digits: usize) -> Vec<String> {
	let count = series.values.len();
	let per = count.div_ceil(WIDTH);
	let columns = count.div_ceil(per);
	let rows = BETWEEN + 2;
	let centre_row = 1 + BETWEEN / 2;
	let mut grid = vec![vec![' '; columns]; rows];
	for column in 0..columns {
		let from = column * per;
		let to = (from + per).min(count);
		let mut between: Vec<usize> = Vec::new();
		let (mut above, mut below) = (false, false);
		for at in from..to {
			let (upper, lower) = limits.points[at];
			let value = series.values[at];
			if value > upper {
				above = true;
			} else if value < lower {
				below = true;
			} else if upper > lower {
				// Row 1 is the upper limit's, and row BETWEEN the lower's.
				let row = 1.0 + ((upper - value) / (upper - lower) * BETWEEN as f64).floor();
				between.push(row.clamp(1.0, BETWEEN as f64) as usize);
			} else {
				between.push(centre_row);
			}
		}
		if above {
			grid[0][column] = '^';
		}
		if below {
			grid[rows - 1][column] = 'v';
		}
		if let (Some(low), Some(high)) = (between.iter().min(), between.iter().max()) {
			if low == high {
				grid[*low][column] = '·';
			} else {
				grid[*high][column] = '┬';
				grid[*low][column] = '┴';
				for cell in &mut grid[low + 1..*high] {
					cell[column] = '│';
				}
			}
		}
	}
	// The limits are ruled, under the points.
	for row in [1, BETWEEN] {
		for cell in &mut grid[row][..columns] {
			if *cell == ' ' {
				*cell = '─';
			}
		}
	}
	let (upper, lower) = limits.points[0];
	(0..rows)
		.map(|row| {
			let (label, tick) = match row {
				r if r == 0 || r == rows - 1 => (String::new(), ' '),
				1 => (format!("UCL {}", shown(upper, digits)), '┼'),
				BETWEEN => (format!("LCL {}", shown(lower, digits)), '┼'),
				r if r == centre_row => (format!("CL {}", shown(limits.centre, digits)), '┼'),
				_ => (String::new(), '┤'),
			};
			format!(
				"{label:>LABEL$} {tick} {}",
				grid[row].iter().collect::<String>()
			)
		})
		.collect()
}

// ---------------------------------------------------------------------------------------
// The answer
// ---------------------------------------------------------------------------------------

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

#[cfg(test)]
mod tests {
	use super::*;

	const SPIKE: &str = "x\n10\n10\n10\n10\n15\n10\n10\n10\n10\n10\n";

	#[test]
	fn individuals_get_their_limits_from_the_moving_range() {
		let out = chart(SPIKE, ',', None, None, "line.csv").expect("a chart");
		assert!(out.starts_with(
			"spc_chart: file=line.csv column=x points=10 individuals\ncentre line 10.500 · \
			 upper limit 13.455 · lower limit 7.545 · sigma 0.985, from the mean moving range\n"
		));
		assert!(
			out.contains("  point 5 (row 5): 15.000, above the upper limit 13.455\n"),
			"{out}"
		);
		assert!(
			out.contains(
				"signals: one point beyond the limits · no run of eight · no trend of six"
			),
			"{out}"
		);
		assert!(out.contains("10 points are few"), "{out}");
	}

	#[test]
	fn subgroups_are_charted_by_their_means_and_their_ranges() {
		let text = "lot,size\nA,1\nA,2\nA,3\nB,2\nB,3\nB,4\nC,3\nC,4\nC,5\nD,1\nD,3\nD,20\n";
		let out = chart(text, ',', Some("SIZE"), Some("lot"), "lots.csv").expect("a chart");
		assert!(
			out.starts_with(
				"spc_chart: file=lots.csv column=size subgroup=lot points=4 subgroup means\n\
				 centre line 4.25 · upper limit 10.64 · lower limit -2.14 · sigma 3.69, from the mean \
				 range of the subgroups at a size of 3\n"
			),
			"{out}"
		);
		assert!(
			out.contains(
				"signals: no point beyond the limits · no run of eight · no trend of six"
			),
			"{out}"
		);
		assert!(
			out.contains(
				"range chart: centre 6.25 · upper limit 16.09 · lower limit 0.00: one point beyond\n"
			),
			"{out}"
		);
		assert!(
			out.contains(
				"  subgroup 4 (rows 10–12, D): range 19.00, above the upper limit 16.09\n"
			),
			"{out}"
		);
	}

	#[test]
	fn a_run_of_eight_and_a_trend_are_found() {
		let text = "x\n1\n2\n3\n4\n5\n6\n7\n8\n20\n20\n20\n20\n20\n20\n20\n20\n";
		let out = chart(text, ',', None, None, "shift.csv").expect("a chart");
		assert!(
			out.contains(
				"signals: 16 points beyond the limits · 2 runs of eight · one trend of six"
			),
			"{out}"
		);
		assert!(
			out.contains(
				"8 in a row on the lower side of the centre line: point 1 (row 1) to point 8 (row 8)"
			),
			"{out}"
		);
		assert!(
			out.contains(
				"8 in a row on the upper side of the centre line: point 9 (row 9) to point 16 (row 16)"
			),
			"{out}"
		);
		assert!(
			out.contains("9 in a row, rising: point 1 (row 1) to point 9 (row 9)"),
			"{out}"
		);
	}

	#[test]
	fn the_picture_marks_a_point_beyond_a_limit_in_its_margin() {
		let series = series(SPIKE, ',', None, None).expect("points");
		let limits = Limits::of(&series);
		let picture = draw(&series, &limits, 3);
		assert_eq!(picture.len(), BETWEEN + 2);
		// Every line has LABEL columns, a space, a tick and a space before the first point. Ten
		// points are ten columns, and the fifth is beyond the upper limit.
		let marks: Vec<char> = picture[0].chars().skip(LABEL + 3).collect();
		assert_eq!(
			marks.iter().filter(|mark| **mark == '^').count(),
			1,
			"{}",
			picture[0]
		);
		assert_eq!(picture[0].chars().nth(LABEL + 3 + 4), Some('^'));
		assert!(picture[1].contains("UCL 13.455"));
		assert!(picture[1 + BETWEEN / 2].contains("CL 10.500"));
		assert!(picture[BETWEEN].contains("LCL 7.545"));
	}

	#[test]
	fn what_cannot_be_charted_says_why() {
		let said = |text: &str, column: Option<&str>, subgroup: Option<&str>| {
			chart(text, ',', column, subgroup, "f.csv")
				.expect_err("refused")
				.to_string()
		};
		assert!(
			said("a,b\n1,2\n", Some("zzz"), None)
				.contains("no column named \"zzz\" in this file; its columns are a, b")
		);
		assert!(
			said("a,b\nx,x\n", None, None)
				.contains("no column of this file is a number in every row")
		);
		assert!(said("a\n1\n", None, None).contains(
			"a chart needs at least two points, and column \"a\" of this file holds 1"
		));
		assert!(said("", None, None).contains("the file is empty"));
		assert!(
			said("a,b\n1,2\n", Some("a"), Some("q"))
				.contains("no column named \"q\" to group by")
		);
	}

	#[test]
	fn a_subgroup_of_one_row_is_left_out_and_counted() {
		let text = "lot,size\nA,1\nA,2\nB,9\nC,4\nC,4\n";
		let out = chart(text, ',', Some("size"), Some("lot"), "f.csv").expect("a chart");
		assert!(
			out.contains("points=2 subgroup means (1 subgroup of one row left out)"),
			"{out}"
		);
		// Two subgroups of one mean and none alike: the ranges are 1 and 0.
		assert!(out.contains("range chart: centre 0.50"), "{out}");
	}

	#[test]
	fn a_row_with_nothing_numeric_is_skipped_and_counted() {
		let text = "x,y\n10,N/A\n10,\n10,1\n10,3\n";
		let out = chart(text, ',', Some("y"), None, "f.csv").expect("a chart");
		assert!(
			out.contains("points=2 individuals (2 rows left out)"),
			"{out}"
		);
	}

	#[test]
	fn streaks_are_read_once_however_long_they_run() {
		let steps = |values: &[f64]| streaks(values.len(), RUN, |at| side(values[at], 0.0));
		assert_eq!(steps(&[1.0; 12]), vec![(0, 11, true)]);
		assert_eq!(steps(&[1.0, 1.0, 1.0]), Vec::<(usize, usize, bool)>::new());
		assert_eq!(steps(&[-1.0; 9]), vec![(0, 8, false)]);
		assert_eq!(
			steps(&[1.0, 1.0, 0.0, 1.0]),
			Vec::<(usize, usize, bool)>::new()
		);
	}
}
