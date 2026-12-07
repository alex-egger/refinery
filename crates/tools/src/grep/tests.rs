//! Tests for grep.

use super::*;

#[test]
fn file_grouped_context_windows_and_files_only_mode() {
	let regex = Regex::new("TARGET").unwrap();
	let mut collector = GrepCollector {
		regex: &regex,
		glob: None,
		context: 1,
		files_only: false,
		compact: false,
		limit: 10,
		match_count: 0,
		file_count: 0,
		truncated: false,
		output_lines: Vec::new(),
		matched_indices: Vec::new(),
		visited_dirs: HashSet::new(),
	};

	let text = "line1\nTARGET_A\nmiddle\nTARGET_B\nline5\ngap_line\nline7\nTARGET_C\n";
	collector.collect_text_matches("src/demo.rs", text);

	assert_eq!(collector.match_count, 3);
	assert_eq!(collector.file_count, 1);
	assert_eq!(collector.output_lines[0], "src/demo.rs:");
	assert_eq!(
		collector.output_lines.iter().filter(|l| *l == "--").count(),
		1
	);
	assert!(
		collector
			.output_lines
			.iter()
			.any(|l| l.starts_with("2#") && l.contains("|TARGET_A"))
	);
	assert!(
		collector
			.output_lines
			.iter()
			.any(|l| l.starts_with("3#") && l.contains(":middle"))
	);

	let mut files_only = GrepCollector {
		regex: &regex,
		glob: None,
		context: 0,
		files_only: true,
		compact: false,
		limit: 10,
		match_count: 0,
		file_count: 0,
		truncated: false,
		output_lines: Vec::new(),
		matched_indices: Vec::new(),
		visited_dirs: HashSet::new(),
	};
	files_only.collect_text_matches("src/demo.rs", text);
	// One filename (and one counted match) per matching file.
	assert_eq!(files_only.output_lines, vec!["src/demo.rs"]);
	assert_eq!(files_only.match_count, 1);
	assert_eq!(files_only.file_count, 1);
}

#[test]
fn multiline_anchor_matching_and_bailout() {
	let regex = RegexBuilder::new("^line").multi_line(true).build().unwrap();
	let mut collector = GrepCollector {
		regex: &regex,
		glob: None,
		context: 0,
		files_only: false,
		compact: false,
		limit: 10,
		match_count: 0,
		file_count: 0,
		truncated: false,
		output_lines: Vec::new(),
		matched_indices: Vec::new(),
		visited_dirs: HashSet::new(),
	};
	let text = "line1\nother\nline3\n";
	collector.collect_text_matches("test.txt", text);
	assert_eq!(collector.match_count, 2);

	// Non-matching text bail out cleanly
	collector.collect_text_matches("nomatch.txt", "abc\ndef\n");
	assert_eq!(collector.match_count, 2);
}

fn test_collector(
	regex: &Regex,
	context: usize,
	files_only: bool,
	limit: usize,
) -> GrepCollector<'_> {
	GrepCollector {
		regex,
		glob: None,
		context,
		files_only,
		compact: false,
		limit,
		match_count: 0,
		file_count: 0,
		truncated: false,
		output_lines: Vec::new(),
		matched_indices: Vec::new(),
		visited_dirs: HashSet::new(),
	}
}

fn anchored_matches(output_lines: &[String]) -> Vec<String> {
	output_lines
		.iter()
		.filter(|line| line.contains('|'))
		.cloned()
		.collect()
}

#[test]
fn context_zero_streams_identical_anchors_and_snippets() {
	let regex = RegexBuilder::new("TARGET")
		.multi_line(true)
		.build()
		.unwrap();
	let text = "start\r\nTARGET_ONE\r\nmiddle\r\nTARGET_TWO\r\n\r\nTARGET_THREE";

	let mut streaming = test_collector(&regex, 0, false, 50);
	streaming.collect_text_matches("src/streaming.rs", text);

	let mut contexted = test_collector(&regex, 1, false, 50);
	contexted.collect_text_matches("src/streaming.rs", text);

	let expected = vec![
		"src/streaming.rs:".to_string(),
		format!("2#{}|TARGET_ONE", line_hash("TARGET_ONE")),
		format!("4#{}|TARGET_TWO", line_hash("TARGET_TWO")),
		format!("6#{}|TARGET_THREE", line_hash("TARGET_THREE")),
	];
	assert_eq!(streaming.output_lines, expected);
	assert_eq!(streaming.match_count, 3);
	assert_eq!(streaming.file_count, 1);
	assert!(!streaming.truncated);

	assert_eq!(contexted.output_lines[0], "src/streaming.rs:");
	assert_eq!(
		anchored_matches(&contexted.output_lines),
		expected[1..].to_vec()
	);
	assert!(
		contexted
			.output_lines
			.iter()
			.any(|line| line.contains(":middle"))
	);
	assert_eq!(contexted.match_count, streaming.match_count);
	assert_eq!(contexted.file_count, streaming.file_count);
}

#[test]
fn context_zero_truncation_and_no_match_files() {
	let regex = RegexBuilder::new("TARGET")
		.multi_line(true)
		.build()
		.unwrap();
	let text = "TARGET_ONE\nTARGET_TWO\nx\nTARGET_THREE\n";

	let mut streaming = test_collector(&regex, 0, false, 2);
	streaming.collect_text_matches("clean.rs", "no hits here\n");
	assert!(streaming.output_lines.is_empty());
	assert_eq!(streaming.file_count, 0);
	streaming.collect_text_matches("hits.rs", text);

	let mut contexted = test_collector(&regex, 1, false, 2);
	contexted.collect_text_matches("clean.rs", "no hits here\n");
	contexted.collect_text_matches("hits.rs", text);

	let expected = vec![
		"hits.rs:".to_string(),
		format!("1#{}|TARGET_ONE", line_hash("TARGET_ONE")),
		format!("2#{}|TARGET_TWO", line_hash("TARGET_TWO")),
	];
	assert_eq!(streaming.output_lines, expected);
	assert_eq!(streaming.match_count, 2);
	assert_eq!(streaming.file_count, 1);
	assert!(streaming.truncated);
	assert_eq!(
		anchored_matches(&contexted.output_lines),
		expected[1..].to_vec()
	);
	assert_eq!(contexted.match_count, 2);
	assert!(contexted.truncated);

	// Once the limit is exhausted, never emit a file header for later hits.
	streaming.collect_text_matches("late.rs", "TARGET_LATE\n");
	assert_eq!(streaming.file_count, 1);
	assert_eq!(streaming.output_lines, expected);
}

#[test]
fn files_only_stops_at_first_match_and_respects_limit() {
	let regex = RegexBuilder::new("TARGET")
		.multi_line(true)
		.build()
		.unwrap();
	let mut files_only = test_collector(&regex, 0, true, 2);

	files_only.collect_text_matches("empty.rs", "no hits\n");
	assert!(files_only.output_lines.is_empty());
	files_only.collect_text_matches("a.rs", "TARGET_1\nTARGET_2\nTARGET_3\n");
	files_only.collect_text_matches("b.rs", "before\r\nTARGET_B\r\nTARGET_B2\r\n");
	assert_eq!(files_only.output_lines, vec!["a.rs", "b.rs"]);
	assert_eq!(files_only.match_count, 2); // one hit counted per file
	assert_eq!(files_only.file_count, 2);
	assert!(!files_only.truncated);

	files_only.collect_text_matches("c.rs", "TARGET_C\n");
	assert_eq!(files_only.output_lines, vec!["a.rs", "b.rs"]);
	assert_eq!(files_only.match_count, 2);
	assert_eq!(files_only.file_count, 2);
	assert!(files_only.truncated);
}

#[test]
fn context_zero_truncates_long_snippets_like_context_mode() {
	let regex = Regex::new("TARGET_LONG").unwrap();
	let long = format!("TARGET_LONG{}", "x".repeat(MAX_GREP_LINE_CHARS));
	let text = format!("{long}\n");

	let mut streaming = test_collector(&regex, 0, false, 10);
	let mut contexted = test_collector(&regex, 1, false, 10);
	streaming.collect_text_matches("long.txt", &text);
	contexted.collect_text_matches("long.txt", &text);

	let expected = format!("1#{}|{}...", line_hash(&long), &long[..MAX_GREP_LINE_CHARS]);
	assert_eq!(
		streaming.output_lines,
		vec!["long.txt:".to_string(), expected.clone()]
	);
	assert_eq!(anchored_matches(&contexted.output_lines), vec![expected]);
}

#[test]
fn streamed_lines_match_split_file_lines_semantics() {
	for text in [
		"a",
		"a\n",
		"a\r\n",
		"a\n\n",
		"a\r\n\r\n",
		"\n",
		"\r\n",
		"a\rb\nc\r\n",
	] {
		assert_eq!(
			iter_file_lines(text).collect::<Vec<_>>(),
			split_file_lines(text).lines,
			"text: {text:?}"
		);
	}

	// Empty text has no lines even for a pattern that matches everything.
	let regex = Regex::new(".*").unwrap();
	let mut streaming = test_collector(&regex, 0, false, 10);
	streaming.collect_text_matches("empty.txt", "");
	assert!(streaming.output_lines.is_empty());
	assert_eq!(streaming.match_count, 0);
	assert_eq!(streaming.file_count, 0);
}

#[test]
fn compact_mode_emits_only_path_hash_anchors_and_shrinks_output() {
	let regex = RegexBuilder::new("TARGET")
		.multi_line(true)
		.build()
		.unwrap();
	let text = (1..=60)
		.map(|n| {
			if n % 10 == 0 {
				format!("TARGET_{n}")
			} else {
				format!("filler line {n}")
			}
		})
		.collect::<Vec<_>>()
		.join("\n");

	let mut normal = test_collector(&regex, 2, false, 50);
	normal.collect_text_matches("src/hits.rs", &text);
	let mut compact = GrepCollector {
		regex: &regex,
		glob: None,
		context: 2,
		files_only: false,
		compact: true,
		limit: 50,
		match_count: 0,
		file_count: 0,
		truncated: false,
		output_lines: Vec::new(),
		matched_indices: Vec::new(),
		visited_dirs: HashSet::new(),
	};
	compact.collect_text_matches("src/hits.rs", &text);

	assert_eq!(compact.match_count, normal.match_count);
	assert_eq!(compact.output_lines.len(), 6);
	for line in &compact.output_lines {
		let (path, rest) = line.split_once(':').unwrap();
		assert_eq!(path, "src/hits.rs");
		let (num, hash) = rest.split_once('#').unwrap();
		assert_eq!(num.parse::<usize>().unwrap() % 10, 0);
		assert_eq!(hash.len(), 2);
		assert!(!line.contains('|'));
	}
	let normal_bytes: usize = normal.output_lines.iter().map(|l| l.len() + 1).sum();
	let compact_bytes: usize = compact.output_lines.iter().map(|l| l.len() + 1).sum();
	println!("grep compact reduction: normal={normal_bytes}B compact={compact_bytes}B");
	assert!(compact_bytes * 3 < normal_bytes);
}

#[test]
fn matched_indices_once_keeps_context_modes_in_parity() {
	let regex = RegexBuilder::new("TARGET")
		.multi_line(true)
		.build()
		.unwrap();
	let text = "TARGET_1\nmiddle\nTARGET_2\nx\ny\nTARGET_3\n";
	for limit in [50, 2] {
		let mut flat = test_collector(&regex, 0, false, limit);
		flat.collect_text_matches("a.rs", text);
		let mut windowed = test_collector(&regex, 3, false, limit);
		windowed.collect_text_matches("a.rs", text);
		assert_eq!(flat.match_count, windowed.match_count, "limit={limit}");
		assert_eq!(flat.truncated, windowed.truncated, "limit={limit}");
		assert_eq!(
			anchored_matches(&flat.output_lines),
			anchored_matches(&windowed.output_lines),
			"limit={limit}"
		);
	}
}
