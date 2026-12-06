//! The arithmetic, in pure functions over the cells alone: the totals, the leader, and
//! the rows and cells that would change it. Nothing here looks at the store.

// ---------------------------------------------------------------------------------------
// The arithmetic, in pure functions over the cells alone
// ---------------------------------------------------------------------------------------

/// A matrix scored as Heuer scores it: a hypothesis's inconsistency is the sum of the positive
/// ratings against it, and the least inconsistent leads. Nothing here says the leader is true.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Scored {
	/// The sum of the positive ratings against each hypothesis, in column order.
	pub totals: Vec<i64>,
	/// The column that leads: the first of the lowest totals.
	pub leader: usize,
	/// Whether the leader's total is shared with another column.
	pub tied: bool,
}

/// Score the cells: one row of effective scores an evidence row, one column a hypothesis, an
/// unrated cell counting as 0 (neutral). `columns` is how many hypotheses there are, which a
/// matrix with no evidence yet still has.
pub(crate) fn scored(cells: &[Vec<i64>], columns: usize) -> Scored {
	let mut totals = vec![0i64; columns];
	for line in cells {
		for (column, score) in line.iter().enumerate() {
			if *score > 0 {
				totals[column] += score;
			}
		}
	}
	let lowest = totals.iter().min().copied().unwrap_or(0);
	let leader = totals
		.iter()
		.position(|total| *total == lowest)
		.unwrap_or(0);
	let tied = totals.iter().filter(|total| **total == lowest).count() > 1;
	Scored {
		totals,
		leader,
		tied,
	}
}

/// How many columns the cells stand in: the width of their rows.
fn width_of(cells: &[Vec<i64>]) -> usize {
	cells.first().map_or(0, |line| line.len())
}

/// The evidence rows whose absence alone changes the leader: for each, the row and the hypothesis
/// that would lead without it.
pub(crate) fn rows_that_change_the_leader(cells: &[Vec<i64>]) -> Vec<(usize, usize)> {
	let mut changing = Vec::new();
	if cells.len() <= 1 {
		// Without the only row there is nothing to compare the leader against.
		return changing;
	}
	let leader = scored(cells, width_of(cells)).leader;
	for row in 0..cells.len() {
		let without: Vec<Vec<i64>> = cells
			.iter()
			.enumerate()
			.filter(|(at, _)| *at != row)
			.map(|(_, line)| line.clone())
			.collect();
		let without = scored(&without, width_of(cells)).leader;
		if without != leader {
			changing.push((row, without));
		}
	}
	changing
}

/// The cells where one rating alone would put another column in front: for each, the row, the
/// column, a score that would do it, and the column that would then lead. When several scores
/// would, the first tried is named, from -2 through 2.
pub(crate) fn cells_that_overturn(cells: &[Vec<i64>]) -> Vec<(usize, usize, i64, usize)> {
	let columns = width_of(cells);
	let leader = scored(cells, columns).leader;
	let mut overturning = Vec::new();
	for (row, line) in cells.iter().enumerate() {
		for (column, current) in line.iter().enumerate() {
			for candidate in [-2i64, -1, 0, 1, 2] {
				if candidate == *current {
					continue;
				}
				let mut tried = cells.to_vec();
				tried[row][column] = candidate;
				let would_lead = scored(&tried, columns).leader;
				if would_lead != leader {
					overturning.push((row, column, candidate, would_lead));
					break;
				}
			}
		}
	}
	overturning
}

/// The evidence rows that discriminate nothing: the same effective score in every column.
pub(crate) fn flat_rows(cells: &[Vec<i64>]) -> Vec<usize> {
	cells
		.iter()
		.enumerate()
		.filter(|(_, line)| line.windows(2).all(|pair| pair[0] == pair[1]))
		.map(|(row, _)| row)
		.collect()
}
