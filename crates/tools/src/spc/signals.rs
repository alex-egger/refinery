//! The signals: a point beyond a limit, a run on one side of the centre line, a trend, and a
//! point of the range chart beyond its limits.

use std::cmp::Ordering;

use super::limits::Limits;
use super::picture::shown;
use super::series::Series;
use super::{RUN, TREND};

/// The side of a value another is on: 1 above, -1 below, 0 on it.
pub(super) fn side(value: f64, other: f64) -> i8 {
	match value.partial_cmp(&other) {
		Some(Ordering::Greater) => 1,
		Some(Ordering::Less) => -1,
		_ => 0,
	}
}

/// The streaks of `long` or more in `steps`, each as the index where it began and the last where
/// it held, and its direction. A streak holds while `steps` keeps to one side of zero.
pub(super) fn streaks(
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
pub(super) fn signals(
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
