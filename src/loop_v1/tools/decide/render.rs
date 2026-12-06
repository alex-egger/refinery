//! A decision weighed and laid out: each criterion's share of the whole, the options ranked by
//! weighted total, the matrix, and the text the `show` action answers — the same text the
//! report draws its numbers from.

use crate::loop_v1::memory::{Decision, counted};

use super::NOT_A_MEASUREMENT;

/// A decision's weighing: the shares, the ranking and the matrix, in the order the decision
/// holds them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Weighing {
	/// One entry a criterion, in its order: its name and the share of the whole it holds.
	pub shares: Vec<(String, f64)>,
	/// The options that have at least one scored pair, highest weighted total first: the
	/// option, then its total.
	pub ranked: Vec<(String, f64)>,
	/// The options nobody has scored a pair for, in the order `open` held them.
	pub unscored: Vec<String>,
	/// One entry an option, in the order `open` held them: its name, then one cell a
	/// criterion — the score as `4`, or `·` where nobody scored.
	pub cells: Vec<(String, Vec<String>)>,
}

/// Weigh a decision. A pair nobody scored is left out of the totals, never read as a zero:
/// an option's total is the sum of the shares of the criteria that were scored for it, each
/// times its score.
pub(crate) fn weighing(decision: &Decision) -> Weighing {
	let whole: f64 = decision
		.criteria
		.iter()
		.map(|criterion| criterion.weight)
		.sum();
	let shares: Vec<(String, f64)> = decision
		.criteria
		.iter()
		.map(|criterion| {
			let share = if whole > 0.0 {
				criterion.weight / whole
			} else {
				0.0
			};
			(criterion.name.clone(), share)
		})
		.collect();
	let share_of = |criterion: &str| {
		shares
			.iter()
			.find(|(name, _)| name == criterion)
			.map(|(_, share)| *share)
			.unwrap_or(0.0)
	};
	let cells: Vec<(String, Vec<String>)> = decision
		.options
		.iter()
		.map(|option| {
			let row = decision
				.criteria
				.iter()
				.map(|criterion| {
					decision
						.scores
						.iter()
						.find(|score| {
							score.option == *option && score.criterion == criterion.name
						})
						.map(|score| score.score.to_string())
						.unwrap_or_else(|| "·".to_string())
				})
				.collect();
			(option.clone(), row)
		})
		.collect();
	let mut ranked: Vec<(String, f64)> = decision
		.options
		.iter()
		.filter_map(|option| {
			let scored = decision
				.scores
				.iter()
				.filter(|score| score.option == *option);
			let mut total = 0.0;
			let mut any = false;
			for score in scored {
				total += share_of(&score.criterion) * score.score as f64;
				any = true;
			}
			any.then_some((option.clone(), total))
		})
		.collect();
	ranked.sort_by(|left, right| right.1.total_cmp(&left.1).then(left.0.cmp(&right.0)));
	let unscored: Vec<String> = decision
		.options
		.iter()
		.filter(|option| !decision.scores.iter().any(|score| score.option == **option))
		.cloned()
		.collect();
	Weighing {
		shares,
		ranked,
		unscored,
		cells,
	}
}

/// The `show` answer: the header, the weighted totals ranked, the matrix, the scores with
/// their reasons, the register and the points, and the sentence that keeps the numbers in
/// their place.
pub(crate) fn show_text(decision: &Decision, when: &str) -> String {
	let weighed = weighing(decision);
	let mut out = format!(
		"decide: decision #{} · \"{}\" · opened {} · {} · {} · {} · shown {}\n\n",
		decision.id,
		decision.question,
		decision.opened_at,
		counted(decision.options.len() as i64, "option"),
		counted(decision.criteria.len() as i64, "criterion"),
		counted(decision.risks.len() as i64, "risk"),
		when
	);
	out.push_str(&totals_text(decision, &weighed));
	out.push_str(&matrix_text(decision, &weighed));
	out.push_str(&reasons_text(decision));
	out.push_str(&register_text(decision));
	out.push_str(&points_text(decision));
	out.push_str(NOT_A_MEASUREMENT);
	out.push('\n');
	out
}

/// The weighted totals, the highest first, the unscored options named after them.
fn totals_text(decision: &Decision, weighed: &Weighing) -> String {
	if decision.criteria.is_empty() {
		return "no criterion yet: name them with action criterion, each with its weight\n\n"
			.to_string();
	}
	let mut out = String::from(
		"weighted totals, the highest first · a pair nobody scored is left out, never a zero:\n",
	);
	if weighed.ranked.is_empty() && weighed.unscored.is_empty() {
		out.push_str("  no option is held yet\n");
	}
	for (at, (option, total)) in weighed.ranked.iter().enumerate() {
		out.push_str(&format!("  {}. {} {:.2} of 5.00\n", at + 1, option, total));
	}
	for option in &weighed.unscored {
		out.push_str(&format!("  · {option} · unscored\n"));
	}
	out.push('\n');
	out
}

/// The matrix: an option a row, a criterion a column, `·` where nobody scored.
fn matrix_text(decision: &Decision, weighed: &Weighing) -> String {
	if decision.options.is_empty() || decision.criteria.is_empty() {
		return String::new();
	}
	let columns: Vec<String> = weighed
		.shares
		.iter()
		.map(|(name, share)| format!("{name} {}%", (share * 100.0).round() as i64))
		.collect();
	let width = weighed
		.cells
		.iter()
		.map(|(option, _)| option.chars().count())
		.max()
		.unwrap_or(0)
		.max("option".len());
	let columns_width: Vec<usize> = columns
		.iter()
		.enumerate()
		.map(|(column, label)| {
			let widest = weighed
				.cells
				.iter()
				.map(|(_, cells)| cells[column].chars().count())
				.max()
				.unwrap_or(0);
			label.chars().count().max(widest).max(2)
		})
		.collect();
	let mut out = String::from(
		"matrix · an option a row, a criterion a column · · where nobody scored:\n",
	);
	let mut head = format!("{:<width$}  ", "option", width = width);
	for (column, label) in columns.iter().enumerate() {
		head.push_str(&format!("{:<cw$}  ", label, cw = columns_width[column]));
	}
	out.push_str(head.trim_end());
	out.push('\n');
	for (option, cells) in &weighed.cells {
		let mut line = format!("{:<width$}  ", option, width = width);
		for (column, cell) in cells.iter().enumerate() {
			line.push_str(&format!("{:<cw$}  ", cell, cw = columns_width[column]));
		}
		out.push_str(line.trim_end());
		out.push('\n');
	}
	out.push('\n');
	out
}

/// Every scored pair with the reason it was given: the argument, written down.
fn reasons_text(decision: &Decision) -> String {
	if decision.scores.is_empty() {
		return String::new();
	}
	let mut out = String::from("the scores, each with its reason:\n");
	for score in &decision.scores {
		out.push_str(&format!(
			"  {} × {} {} · \"{}\"\n",
			score.option, score.criterion, score.score, score.reason
		));
	}
	out.push('\n');
	out
}

/// The register: what could go wrong, how likely, what it costs, what is done about it.
fn register_text(decision: &Decision) -> String {
	if decision.risks.is_empty() {
		return String::new();
	}
	let mut out = String::from("the register:\n");
	for (at, risk) in decision.risks.iter().enumerate() {
		out.push_str(&format!(
			"  R{} {} · likelihood {} · impact {} · mitigation {}\n",
			at + 1,
			risk.text,
			risk.likelihood,
			risk.impact,
			risk.mitigation
		));
	}
	out.push('\n');
	out
}

/// The decision points, each with the options it would hold and the watch it became.
fn points_text(decision: &Decision) -> String {
	if decision.points.is_empty() {
		return String::new();
	}
	let mut out = String::from("the points:\n");
	for (at, point) in decision.points.iter().enumerate() {
		out.push_str(&format!("  P{} {}", at + 1, point.trigger));
		if !point.options.is_empty() {
			out.push_str(&format!(" · would hold: {}", point.options.join(", ")));
		}
		if point.watch.is_empty() {
			out.push_str(" · no watch");
		} else {
			out.push_str(&format!(" · watch {}", point.watch));
		}
		out.push('\n');
	}
	out.push('\n');
	out
}
