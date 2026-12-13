use super::*;
use refinery_memory::{AchEvidence, AchHypothesis, AchRating};

fn matrix() -> AchMatrix {
	AchMatrix {
		id: 4,
		question: "Is the exercise a prelude?".to_string(),
		opened_at: "2026-12-06T02:03:00Z".to_string(),
		hypotheses: vec![
			AchHypothesis {
				number: 1,
				text: "a drill".to_string(),
			},
			AchHypothesis {
				number: 2,
				text: "a probe".to_string(),
			},
			AchHypothesis {
				number: 3,
				text: "signalling".to_string(),
			},
		],
		evidence: vec![
			AchEvidence {
				number: 1,
				text: "two battalions at the railhead".to_string(),
				source_id: 12,
				source_title: Some("Rail movement".to_string()),
			},
			AchEvidence {
				number: 2,
				text: "leave cancelled".to_string(),
				source_id: 13,
				source_title: None,
			},
		],
		ratings: vec![
			AchRating {
				evidence: 1,
				hypothesis: 1,
				score: 2,
				note: String::new(),
				by: "model".to_string(),
			},
			AchRating {
				evidence: 1,
				hypothesis: 2,
				score: -2,
				note: String::new(),
				by: "model".to_string(),
			},
			AchRating {
				evidence: 2,
				hypothesis: 3,
				score: 1,
				note: String::new(),
				by: "user".to_string(),
			},
		],
	}
}

#[test]
fn the_matrix_is_drawn_with_the_leader_marked_in_weight_and_in_words() {
	let lines = matrix_lines(&matrix());
	let drawn: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
	let joined = drawn.join("\n");
	assert!(
		drawn[0].starts_with(
			"ach #4 · \"Is the exercise a prelude?\" · 3 hypotheses · 2 evidence rows · "
		),
		"{}",
		drawn[0]
	);
	assert!(drawn[0].contains("/ach rate"), "{}", drawn[0]);
	assert!(
		drawn[1].contains("H1 a drill") && drawn[1].contains("H3 signalling"),
		"{}",
		drawn[1]
	);
	let row = drawn
		.iter()
		.find(|line| line.starts_with("E2 [S13] leave cancelled"))
		.unwrap_or_else(|| panic!("the row is drawn:\n{joined}"));
	assert!(
		row.contains("the snapshot is no longer kept"),
		"a source that has left the file is said so: {row}"
	);
	assert!(row.trim_end().ends_with("+1"), "{row}");
	let total = drawn
		.iter()
		.find(|line| line.starts_with("total"))
		.unwrap_or_else(|| panic!("the totals are drawn:\n{joined}"));
	assert!(total.contains("← leads"), "the leader is marked: {total}");
	assert!(
		joined.contains("inconsistency totals, the lowest first: H2 0 (leads) · H3 1 · H1 2"),
		"the leader is named in words:\n{joined}"
	);
	assert!(
		joined.contains("1 cell overridden by you (/ach rate)"),
		"\n{joined}"
	);
	assert!(
		joined.contains("no hypothesis is ever called true"),
		"\n{joined}"
	);
}

#[test]
fn an_empty_matrix_is_a_header_and_how_to_start() {
	let mut empty = matrix();
	empty.evidence.clear();
	empty.ratings.clear();
	let joined = matrix_lines(&empty)
		.iter()
		.map(|line| line.to_string())
		.collect::<Vec<_>>()
		.join("\n");
	assert!(joined.contains("0 evidence rows"), "{joined}");
	assert!(joined.contains("no evidence yet"), "{joined}");
}
