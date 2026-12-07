//! Tests for `spc_chart`: the limits, the picture, the signals, and what the answer says when a
//! file cannot be charted.

use super::limits::Limits;
use super::picture::draw;
use super::series::series;
use super::signals::{side, streaks};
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
	assert!(
		said("a\n1\n", None, None).contains(
			"a chart needs at least two points, and column \"a\" of this file holds 1"
		)
	);
	assert!(said("", None, None).contains("the file is empty"));
	assert!(
		said("a,b\n1,2\n", Some("a"), Some("q")).contains("no column named \"q\" to group by")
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
