//! The column read: the file's records to the tool's limit, the column to chart and the one that
//! groups the rows, and the points with a range beside each.

use rig::tool::ToolExecutionError;

use super::MAX_ROWS;
use super::limits::mean;
use crate::data::{NULL_WORDS, header_names};

/// What is charted.
pub(super) struct Series {
	/// The column's name as the header gives it.
	pub(super) column: String,
	/// The column the rows are grouped by, when they are.
	pub(super) by: Option<String>,
	/// Each point: a measurement, or the mean of a subgroup.
	pub(super) values: Vec<f64>,
	/// The file's row of each point, the header not counted. A subgroup's is its first row.
	pub(super) rows: Vec<usize>,
	/// Each subgroup's last row, when the rows are grouped.
	pub(super) ends: Option<Vec<usize>>,
	/// Each subgroup's label, when the rows are grouped.
	pub(super) labels: Option<Vec<String>>,
	/// The rows in each subgroup, when the rows are grouped.
	pub(super) sizes: Option<Vec<usize>>,
	/// The range beside each point: a subgroup's range, or the moving range up to it. The first
	/// point has none.
	pub(super) ranges: Vec<Option<f64>>,
	/// Rows left out for holding nothing numeric, or no subgroup.
	pub(super) skipped: usize,
	/// Subgroups left out for holding a single row, which has no range.
	pub(super) singles: usize,
	/// The file was cut at this tool's limit.
	pub(super) cut: bool,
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
	match (
		points.ends.as_mut(),
		points.labels.as_mut(),
		points.sizes.as_mut(),
	) {
		(Some(ends), Some(labels), Some(sizes)) => {
			ends.push(row + held.len() - 1);
			labels.push(label);
			sizes.push(held.len());
		}
		_ => refinery_base::invariant(
			"a grouped chart's points were collected without their end rows, labels or sizes",
		),
	}
}

/// The column of a file as points, in the file's order. Each row is a point unless `subgroup`
/// names a column: then each run of consecutive rows with one value in it is a subgroup, and its
/// point is the subgroup's mean, with its range beside it.
pub(super) fn series(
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
				let Some(value) = value.filter(|_| !label.is_empty()) else {
					close(&mut points, &held, &mut open);
					held.clear();
					points.skipped += 1;
					continue;
				};
				if open.as_ref().is_none_or(|(_, name)| name.as_str() != label) {
					// A new run of one value begins.
					close(&mut points, &held, &mut open);
					held.clear();
					open = Some((row, label.chars().take(32).collect()));
				}
				held.push(value);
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
