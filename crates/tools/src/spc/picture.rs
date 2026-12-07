//! The picture: the chart ruled with its limits, each point drawn, a point beyond a limit marked
//! in its margin column, and the digits that tell the limits apart.

use super::limits::Limits;
use super::series::Series;
use super::{BETWEEN, LABEL, WIDTH};

/// The digits that tell the limits apart: two beyond the digits of sigma.
pub(super) fn digits(spread: f64) -> usize {
	if spread.is_nan() || spread <= 0.0 {
		return 2;
	}
	(2.0 - spread.log10().floor()).clamp(0.0, 5.0) as usize
}

pub(super) fn shown(value: f64, digits: usize) -> String {
	format!("{value:.digits$}")
}

/// The chart as a picture: the limits ruled, each point a dot, a column of points a bar, and a
/// mark in the margin for a point beyond a limit. Its labels take [`LABEL`] columns, a space, a
/// tick and a space before the first point.
pub(super) fn draw(series: &Series, limits: &Limits, digits: usize) -> Vec<String> {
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
