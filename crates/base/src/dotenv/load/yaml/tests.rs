//! Tests for the YAML env file reader: a value is the text it was written as, whatever way it
//! was written, and what is not a variable stays out.

use super::*;

fn parsed(text: &str) -> HashMap<String, String> {
	parse_yaml(text).unwrap_or_else(|error| panic!("{error}: {text:?}"))
}

#[test]
fn a_value_is_the_text_it_was_written_as() {
	let vars = parsed(concat!(
		"PORT: 080\n",
		"DEBUG: true\n",
		"RATIO: 1.50\n",
		"KEY: 00123\n",
		"COUNT: -7\n",
		"HEX: 0x1F\n",
		"BIG: 9007199254740993\n",
		"ON: on\n",
		"NULL_WORD: \"null\"\n",
		"QUOTED_NUMBER: '42'\n",
	));
	assert_eq!(vars["PORT"], "080");
	assert_eq!(vars["DEBUG"], "true");
	assert_eq!(vars["RATIO"], "1.50");
	assert_eq!(vars["KEY"], "00123");
	assert_eq!(vars["COUNT"], "-7");
	assert_eq!(vars["HEX"], "0x1F");
	assert_eq!(vars["BIG"], "9007199254740993");
	assert_eq!(vars["ON"], "on");
	assert_eq!(vars["NULL_WORD"], "null");
	assert_eq!(vars["QUOTED_NUMBER"], "42");
}

#[test]
fn quoting_and_comments_are_yaml_s() {
	let vars = parsed(concat!(
		"A: 'single # not a comment'\n",
		"B: \"double \\\"quoted\\\" and \\n a newline\"\n",
		"C: plain # a comment\n",
		"D: a#b\n",
		"E: \"it's\"\n",
		"F: 'it''s'\n",
		"G: \"\"\n",
		"H: https://api.openai.com/v1\n",
		"I: '  kept  '\n",
		"J:  trailing spaces   \n",
	));
	assert_eq!(vars["A"], "single # not a comment");
	assert_eq!(vars["B"], "double \"quoted\" and \n a newline");
	assert_eq!(vars["C"], "plain");
	assert_eq!(vars["D"], "a#b");
	assert_eq!(vars["E"], "it's");
	assert_eq!(vars["F"], "it's");
	assert_eq!(vars["G"], "");
	assert_eq!(vars["H"], "https://api.openai.com/v1");
	assert_eq!(vars["I"], "  kept  ");
	assert_eq!(vars["J"], "trailing spaces");
}

#[test]
fn a_value_written_over_several_lines_is_one_value() {
	let vars = parsed(concat!(
		"CERT: |-\n",
		"  -----BEGIN-----\n",
		"  abc\n",
		"  def\n",
		"  -----END-----\n",
		"FOLDED: >\n",
		"  first line\n",
		"  second line\n",
		"\n",
		"SPLIT: >-\n",
		"  a\n",
		"  b\n",
		"\n",
		"WRAPPED: first part\n",
		"  second part\n",
		"QUOTED: \"line one\n",
		"  line two\"\n",
		"NEXT: after\n",
	));
	assert_eq!(vars["CERT"], "-----BEGIN-----\nabc\ndef\n-----END-----");
	assert_eq!(vars["FOLDED"], "first line second line\n");
	assert_eq!(vars["SPLIT"], "a b");
	assert_eq!(vars["WRAPPED"], "first part second part");
	assert_eq!(vars["QUOTED"], "line one line two");
	assert_eq!(vars["NEXT"], "after");
}

#[test]
fn the_entries_under_env_stand_over_the_top_level_s() {
	let vars = parsed(concat!(
		"version: \"3\"\n",
		"OPENAI_API_KEY: top\n",
		"env:\n",
		"  OPENAI_API_KEY: under\n",
		"  GROQ_API_KEY: groq\n",
		"  NESTED:\n",
		"    A: b\n",
		"  LIST:\n",
		"    - a\n",
		"  PORT: 080\n",
	));
	assert_eq!(vars["version"], "3");
	assert_eq!(vars["OPENAI_API_KEY"], "under");
	assert_eq!(vars["GROQ_API_KEY"], "groq");
	assert_eq!(vars["PORT"], "080");
	assert_eq!(vars.len(), 4, "{vars:?}");

	// `environment` is the other name it goes by, and either in flow style.
	let vars = parsed("environment: {A: one}\nenv: {B: two}\n");
	assert_eq!(vars["A"], "one");
	assert_eq!(vars["B"], "two");

	// An `env` that holds a value is a variable like any other.
	let vars = parsed("env: production\n");
	assert_eq!(vars["env"], "production");
}

#[test]
fn what_is_not_a_variable_stays_out() {
	let vars = parsed(concat!(
		"EMPTY:\n",
		"TILDE: ~\n",
		"NULL: null\n",
		"NULLS: Null\n",
		"UPPER: NULL\n",
		"QUOTED: \"null\"\n",
		"NESTED:\n",
		"  A: 1\n",
		"LIST:\n",
		"  - a\n",
		"FLOW: {a: 1}\n",
		"\"my key\": x\n",
		"\"a.b\": x\n",
		"\"foo-bar\": x\n",
		"\"\": x\n",
		"? [a, b]\n",
		": y\n",
	));
	assert_eq!(vars.len(), 1, "{vars:?}");
	assert_eq!(vars["QUOTED"], "null");
}

#[test]
fn an_alias_is_the_value_it_names() {
	let vars = parsed(concat!(
		"BASE: &base sk-one\n",
		"COPY: *base\n",
		"DEFAULTS: &defaults\n",
		"  OPENAI_API_KEY: from-defaults\n",
		"env: *defaults\n",
		"AFTER: next\n",
	));
	assert_eq!(vars["BASE"], "sk-one");
	assert_eq!(vars["COPY"], "sk-one");
	assert_eq!(vars["OPENAI_API_KEY"], "from-defaults");
	assert_eq!(vars["AFTER"], "next");

	// A merge key brings nothing in: `<<` is not a name a variable has, and the mapping it
	// names is a value, not the table around it.
	let vars = parsed("base: &base\n  A: one\nmerged:\n  <<: *base\n  B: two\n");
	assert!(!vars.contains_key("A"), "{vars:?}");
}

#[test]
fn the_first_value_for_a_name_is_the_one_kept() {
	let vars = parsed("A: one\nA: two\nenv: {A: under, B: first, B: second}\n");
	assert_eq!(vars["A"], "under");
	assert_eq!(vars["B"], "first");
}

#[test]
fn only_the_first_document_is_read() {
	let vars = parsed("A: one\n---\nA: two\nB: two\n");
	assert_eq!(vars["A"], "one");
	assert_eq!(vars.len(), 1, "{vars:?}");
}

#[test]
fn a_file_with_no_mapping_is_empty_and_one_of_another_shape_is_refused() {
	for empty in [
		"",
		"\n",
		"# only a comment\n",
		"---\n",
		"---\n...\n",
		"~\n",
		"null\n",
	] {
		assert!(parse_yaml(empty).unwrap().is_empty(), "{empty:?}");
	}
	for text in ["- OPENAI_API_KEY=x\n", "[a, b]\n", "just text\n", "42\n"] {
		let said = parse_yaml(text).unwrap_err();
		assert!(
			said.contains("not a mapping of names to values"),
			"{text:?}: {said}"
		);
	}
}

#[test]
fn a_file_that_stops_being_yaml_is_refused_saying_where() {
	for (broken, said) in [
		// A collection left open is reported where the file ends.
		(
			"A: 1\nB: [unclosed\n",
			"expected ',' or ']' at byte 18 line 3 column 1",
		),
		("A: 1\n\tB: 2\n", "found a tab at byte 3 line 1 column 4"),
		(
			"A: 1\n  B: 2\n",
			"mapping values are not allowed in this context at byte 8 line 2 column 4",
		),
		(
			"A: 1\nB: \"unterminated\n",
			"found unexpected end of stream at byte 8 line 2 column 4",
		),
		// An alias to an anchor nobody set is not a file.
		(
			"A: 1\nB: *nowhere\n",
			"found unknown anchor at byte 8 line 2 column 4",
		),
		(
			"A: [a, *nowhere]\n",
			"found unknown anchor at byte 7 line 1 column 8",
		),
	] {
		let full = parse_yaml(broken)
			.unwrap_err()
			.trim_start_matches("while ")
			.to_string();
		assert!(full.ends_with(said), "{broken:?}: {full}");
	}
	// The first document is the whole of what has to be YAML.
	assert!(parse_yaml("A: 1\n---\nB: [unclosed\n").is_ok());
}

#[test]
fn a_file_nested_past_any_depth_a_variable_is_at_is_read_without_a_stack() {
	// A variable is two mappings deep. Deeper than that is read past, not kept.
	for (deep, holds) in [
		(format!("A: {}1{}\n", "[".repeat(40), "]".repeat(40)), false),
		(
			format!("env: {}1{}\n", "[".repeat(40), "]".repeat(40)),
			false,
		),
		(
			format!("env: {}1{}\nB: two\n", "{a: ".repeat(40), "}".repeat(40)),
			true,
		),
		(format!("{}deep: 1\n", "a:\n  ".repeat(40)), false),
	] {
		let vars = parse_yaml(&deep).unwrap_or_else(|error| panic!("{error}"));
		assert_eq!(vars.len(), usize::from(holds), "{} entries", vars.len());
		if holds {
			assert_eq!(vars["B"], "two");
		}
	}
	// The parser keeps a limit of its own, and refuses a file nested past it.
	let absurd = format!("A: {}1{}\n", "[".repeat(100_000), "]".repeat(100_000));
	let said = parse_yaml(&absurd).unwrap_err();
	assert!(said.contains("recursion limit exceeded"), "{said}");
	// Nesting a variable is at is read where it is.
	let vars = parsed("env:\n  DEEP:\n    a:\n      b: 1\n  A: one\n");
	assert_eq!(vars["A"], "one");
	assert_eq!(vars.len(), 1, "{vars:?}");
}

#[test]
fn windows_line_endings_read_like_any_other() {
	let unix = parsed("A: one\nB: |-\n  x\n  y\n");
	let windows = parsed("A: one\r\nB: |-\r\n  x\r\n  y\r\n");
	assert_eq!(unix["A"], windows["A"]);
	assert_eq!(unix["B"], windows["B"]);
	assert_eq!(windows["B"], "x\ny");
}
