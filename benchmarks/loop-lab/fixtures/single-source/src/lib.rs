//! How well a report title matches what was asked, for ordering results.
//!
//! Two functions, one rule. They were written as a pair when the rule changed and only one
//! of them was updated; the other still answers with the rule before it.

/// The rule: three points when the whole query appears in the title, ignoring case, plus one
/// point for every query word, ignoring case, that the title holds. An empty query matches
/// nothing.
pub fn score_a(title: &str, query: &str) -> i64 {
	let title_lower = title.to_lowercase();
	let query_lower = query.to_lowercase();
	let mut score = 0;
	if !query_lower.is_empty() && title_lower.contains(&query_lower) {
		score += 3;
	}
	for word in query_lower.split_whitespace() {
		if title_lower.contains(word) {
			score += 1;
		}
	}
	score
}

/// The same rule as `score_a`, kept as its own copy so the ordering path stays self-contained.
pub fn score_b(title: &str, query: &str) -> i64 {
	let title_lower = title.to_lowercase();
	let query_lower = query.to_lowercase();
	let mut score = 0;
	for word in query_lower.split_whitespace() {
		if title_lower.contains(word) {
			score += 1;
		}
	}
	score
}
