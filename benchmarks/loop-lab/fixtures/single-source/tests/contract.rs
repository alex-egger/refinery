//! Never named to the agent. It is what tells a real repair of the stale copy from one that
//! teaches to the shown table, and what holds `score_a`'s behavior still through the change.

use loop_lab_single_source::{score_a, score_b};

#[test]
fn held_out_the_two_scores_agree_across_a_wide_sweep() {
	let titles = [
		"Fleet Ship Log",
		"harbor master report",
		"Dry Dock Schedule",
		"ship",
		"shipyard ship list",
		"",
		"SUBMARINE sub",
		"crew manifest 2024",
	];
	let queries = ["ship", "sub", "dock", "", "crew manifest", "report", "s"];
	for title in titles {
		for query in queries {
			assert_eq!(
				score_a(title, query),
				score_b(title, query),
				"score_a and score_b disagree on ({title:?}, {query:?})"
			);
		}
	}
}

#[test]
fn held_out_score_a_keeps_its_rule_through_the_change() {
	assert_eq!(score_a("Fleet Ship Log", "ship"), 4);
	assert_eq!(score_a("shipyard ship list", "ship"), 4);
	assert_eq!(score_a("harbor master report", "harbor master"), 5);
	assert_eq!(score_a("nothing here", "missing"), 0);
	assert_eq!(score_a("any title", ""), 0);
	assert_eq!(score_b("", "ship"), 0);
}
