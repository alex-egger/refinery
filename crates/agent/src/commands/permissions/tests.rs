use super::*;

fn tools() -> Vec<String> {
	["read_file", "grep", "write_file", "delete_file", "shell"]
		.iter()
		.map(|name| name.to_string())
		.collect()
}

#[test]
fn permissions_takes_a_tool_a_class_or_everything() {
	let tools = tools();
	assert_eq!(
		parse("allow reads", &tools).unwrap(),
		Change::Answer {
			group: Group::Class(PermissionClass::Read),
			rule: Rule::Allow
		}
	);
	assert_eq!(
		parse("  BLOCK delete_file ", &tools).unwrap(),
		Change::Answer {
			group: Group::Tool("delete_file".into()),
			rule: Rule::Block
		}
	);
	assert_eq!(
		parse("ask grep", &tools).unwrap(),
		Change::TakeBack(Group::Tool("grep".into()))
	);
	assert_eq!(
		parse("ask all", &tools).unwrap(),
		Change::TakeBack(Group::All)
	);
	assert_eq!(
		parse("off all", &tools).unwrap(),
		Change::Answer {
			group: Group::All,
			rule: Rule::Block
		}
	);
	assert_eq!(parse("reset", &tools).unwrap(), Change::Reset);
	assert_eq!(
		parse("always grep", &tools).unwrap(),
		Change::Always(Group::Tool("grep".into()))
	);
}

#[test]
fn permissions_refuses_what_it_cannot_answer_for() {
	let tools = tools();
	for (words, says) in [
		("allow shell", "asks every time"),
		("allow nope", "not a tool here"),
		("allow", "usage"),
		("permit reads", "usage"),
	] {
		let error = parse(words, &tools).unwrap_err();
		assert!(error.to_string().contains(says), "{words}: {error}");
	}
}

#[test]
fn always_keeps_a_tool_and_never_a_class_the_shell_or_a_tool_that_is_not_here() {
	let tools = tools();
	let class = parse("always reads", &tools)
		.expect_err("a class is answered for the run, not kept")
		.to_string();
	assert!(class.contains("keeps one tool"), "{class}");
	let shell = parse("always shell", &tools)
		.expect_err("the shell asks every time")
		.to_string();
	assert!(shell.contains("asks every time"), "{shell}");
	let missing = parse("always nope", &tools)
		.expect_err("a tool that does not exist is refused")
		.to_string();
	assert!(missing.contains("not a tool here"), "{missing}");
}

#[test]
fn the_table_covers_the_tools_a_session_offers_by_class() {
	let lines = build_lines(&tools());
	let text: Vec<String> = lines
		.iter()
		.map(|line| {
			line.spans
				.iter()
				.map(|span| span.content.to_string())
				.collect()
		})
		.collect();
	// Which answers hold is other tests' business, so only the shape is checked here.
	assert_eq!(
		text[0],
		"a tool asks before it runs, until you answer for it"
	);
	assert!(
		text.iter().any(|row| row.starts_with("  read ")
			&& row.contains("read_file")
			&& row.contains("grep")),
		"{text:?}"
	);
	assert!(
		text.iter().any(|row| row.starts_with("  write ")
			&& row.contains("write_file")
			&& row.contains("delete_file")),
		"{text:?}"
	);
	assert!(
		text.iter()
			.any(|row| row.contains("shell     asks every time")),
		"{text:?}"
	);
	assert!(
		text.iter()
			.any(|row| row.contains("at the prompt: y once · a always")),
		"{text:?}"
	);
	// The row that names what is kept, whatever a workspace keeps: the table always has it.
	assert!(
		text.iter()
			.any(|row| row.starts_with("  kept      ") && row.contains("none")),
		"{text:?}"
	);
	assert_eq!(text.last().unwrap(), USAGE);
	assert_eq!(lines.len(), 8);
}
