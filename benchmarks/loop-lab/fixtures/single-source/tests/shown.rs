use loop_lab_single_source::{score_a, score_b};

#[test]
fn both_scores_answer_the_shown_table_the_same_way() {
	let table = [
		("fleet ship log", "ship", 4),
		("fleet ship log", "sub", 0),
		("harbor master report", "harbor", 4),
		("dry dock schedule", "dock", 4),
	];
	for (title, query, expected) in table {
		assert_eq!(score_a(title, query), expected, "score_a({title:?}, {query:?})");
		assert_eq!(score_b(title, query), expected, "score_b({title:?}, {query:?})");
	}
}
