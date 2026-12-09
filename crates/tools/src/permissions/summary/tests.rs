use super::*;

#[test]
fn a_summary_names_what_the_call_is_about() {
	assert_eq!(
		summary(r#"{"file":"src/main.rs","start_line":40,"end_line":120}"#),
		"file src/main.rs · end_line 120 · start_line 40"
	);
	assert_eq!(
		summary(r#"{"pattern":"TODO","path":"src"}"#),
		"path src · pattern TODO"
	);
	assert_eq!(
		summary(r#"{"url":"https://example.com/a","max_chars":4000}"#),
		"url https://example.com/a · max_chars 4000"
	);
	// A file's content is one argument like any other: its first line, cut short.
	let write = serde_json::json!({"path": "notes/a.md", "content": "# Title\n\nbody"});
	assert_eq!(
		summary(&write.to_string()),
		"path notes/a.md · content # Title"
	);
	assert_eq!(summary("{}"), "");
	assert_eq!(summary("not json"), "not json");
}

#[test]
fn a_long_value_is_cut_and_a_long_list_is_counted() {
	let long = "x".repeat(200);
	assert_eq!(
		summary(&format!(r#"{{"path":"{long}"}}"#)),
		format!("path {}…", "x".repeat(71))
	);
	assert_eq!(
		summary(r#"{"files":["a.rs","b.rs","c.rs","d.rs","e.rs"]}"#),
		"files 5 items"
	);
	assert_eq!(summary(r#"{"files":["a.rs","b.rs"]}"#), "files a.rs, b.rs");
	// A record with no text in it is left out rather than dumped.
	assert_eq!(
		summary(r#"{"file":"a.rs","ranges":[{"from":1,"to":2}]}"#),
		"file a.rs"
	);
	assert_eq!(summary(r#"{"flag":true,"n":3}"#), "flag true · n 3");
}

#[test]
fn a_delegation_shows_what_would_be_delegated() {
	let tasks = serde_json::json!({
		"summary_only": true,
		"tasks": [
			{"prompt": "Map src/tui: list each module and what it owns", "role": "research"},
			{"prompt": "Map src/swarm: the same, briefly", "role": "research"},
			{"path": "src/lib.rs", "hash": "abc"}
		]
	});
	assert_eq!(
		summary(&tasks.to_string()),
		concat!(
			"tasks 3: \"Map src/tui: list each module and what it o…\" · ",
			"\"Map src/swarm: the same, briefly\" · \"src/lib.rs\"",
			" · summary_only true"
		),
		"the list leads, each record by what it is, and the rest follows"
	);
}
