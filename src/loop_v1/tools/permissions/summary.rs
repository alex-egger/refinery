//! One line on what a call is about, made of its arguments: the path, pattern, URL or query it
//! names, each cut short.

use serde_json::Value;
/// One line on what a call is about, made of its arguments: the path, pattern, URL or query it
/// names. A long value shows its first line, cut short. An empty line means no arguments.
pub(super) fn summary(args: &str) -> String {
	let Ok(Value::Object(map)) = serde_json::from_str::<Value>(args) else {
		return one_line(args, LIMIT);
	};
	// JSON lists a call's arguments by name; what the call is on goes first.
	let mut keys: Vec<&String> = map.keys().collect();
	keys.sort_by_key(|key| {
		LEADS
			.iter()
			.position(|lead| *lead == key.as_str())
			.unwrap_or(usize::MAX)
	});
	let parts: Vec<String> = keys
		.into_iter()
		.filter_map(|key| short(key, &map[key]))
		.collect();
	if parts.is_empty() {
		return String::new();
	}
	one_line(&parts.join(" · "), LIMIT)
}

/// The arguments that say what a call is on, the most telling first.
const LEADS: &[&str] = &[
	"prompt", "path", "file", "files", "command", "url", "query", "pattern", "task", "tasks",
	"name", "text",
];

/// How much of a call's arguments the prompt shows.
const LIMIT: usize = 200;
/// How much of any one argument.
const ARG_LIMIT: usize = 72;
/// A list longer than this is summarized as its length.
const LIST_LIMIT: usize = 4;
/// How much of any one record in a list.
const ITEM_LIMIT: usize = 44;

/// `key value` for an argument a person can read at a glance.
fn short(key: &str, value: &Value) -> Option<String> {
	let text = match value {
		Value::String(text) => one_line(text, ARG_LIMIT),
		Value::Number(_) | Value::Bool(_) => value.to_string(),
		Value::Array(items) if items.iter().all(|item| item.is_string()) => {
			if items.len() > LIST_LIMIT {
				format!("{} items", items.len())
			} else {
				items
					.iter()
					.filter_map(Value::as_str)
					.map(|item| one_line(item, ARG_LIMIT))
					.collect::<Vec<_>>()
					.join(", ")
			}
		}
		// A list of records shows what each one is: the prompt of a task, the path of a file.
		Value::Array(items) if items.iter().all(Value::is_object) => {
			if items.len() > LIST_LIMIT {
				format!("{} items", items.len())
			} else {
				let shown: Vec<String> = items.iter().filter_map(lead_of).collect();
				if shown.is_empty() {
					return None;
				}
				format!(
					"{}: {}",
					items.len(),
					shown
						.iter()
						.map(|lead| format!("\"{lead}\""))
						.collect::<Vec<_>>()
						.join(" · ")
				)
			}
		}
		_ => return None,
	};
	Some(format!("{key} {text}"))
}

/// The one line of a task, file or other record that says what it is: its prompt, task or
/// description, else the first of [`LEADS`] it has, else its first text.
fn lead_of(item: &Value) -> Option<String> {
	let Value::Object(map) = item else {
		return None;
	};
	let text = |value: &Value| value.as_str().map(|text| one_line(text, ITEM_LIMIT));
	["prompt", "task", "description"]
		.into_iter()
		.find_map(|key| map.get(key).and_then(text))
		.or_else(|| {
			map.keys()
				.find(|key| LEADS.contains(&key.as_str()))
				.and_then(|key| text(&map[key]))
		})
		.or_else(|| map.values().find_map(text))
}

/// The first line of `text`, with its runs of spaces folded, cut to `max` characters. Control
/// characters never appear.
fn one_line(text: &str, max: usize) -> String {
	let line = text
		.lines()
		.map(str::trim)
		.find(|line| !line.is_empty())
		.unwrap_or("");
	let mut flat = String::new();
	let mut kept = 0;
	let mut chars = line.chars();
	for ch in chars.by_ref() {
		if ch.is_control() || (ch == ' ' && flat.ends_with(' ')) {
			continue;
		}
		if kept == max {
			if chars.any(|rest| !rest.is_whitespace() && !rest.is_control()) {
				flat.pop();
				flat.push('…');
			}
			break;
		}
		flat.push(ch);
		kept += 1;
	}
	flat
}

#[cfg(test)]
mod tests {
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
				{"prompt": "Map src/loop_v1/tui: list each module and what it owns", "role": "research"},
				{"prompt": "Map src/loop_v1/swarm: the same, briefly", "role": "research"},
				{"path": "src/lib.rs", "hash": "abc"}
			]
		});
		assert_eq!(
			summary(&tasks.to_string()),
			concat!(
				"tasks 3: \"Map src/loop_v1/tui: list each module and w…\" · ",
				"\"Map src/loop_v1/swarm: the same, briefly\" · \"src/lib.rs\"",
				" · summary_only true"
			),
			"the list leads, each record by what it is, and the rest follows"
		);
	}
}
