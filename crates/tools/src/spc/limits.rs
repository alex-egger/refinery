//! The limits: three sigma of the file's own variation, from the moving range when each row is a
//! point and from the ranges of subgroups when a column groups them, with the constants the
//! charts, by subgroup size, are tabulated.

use super::series::Series;

// The constants of the charts, by subgroup size: index 0 is a subgroup of two.
/// The limits of the means, in units of the mean range.
/// The largest subgroup the constants are tabulated for here.
const LARGEST: usize = 25;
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
/// The lines of a chart, as this file's own variation gives them.
pub(super) struct Limits {
	pub(super) centre: f64,
	/// Three sigma.
	pub(super) sigma: f64,
	/// Each point's upper and lower limit.
	pub(super) points: Vec<(f64, f64)>,
	/// The mean range, and each point's range chart limits, lower and upper. A point with no
	/// range has none.
	pub(super) range_centre: f64,
	pub(super) ranges: Vec<Option<(f64, f64)>>,
	/// The size the constants were taken at, when the rows are grouped.
	pub(super) size: Option<usize>,
	/// The subgroups are not all one size, and each point's limits are its own.
	pub(super) unequal: bool,
}

pub(super) fn mean(values: &[f64]) -> f64 {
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
	pub(super) fn of(series: &Series) -> Self {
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
