//! `/permissions`: which tools ask before they run, and answering for them up front.
//!
//! A tool asks every time until the user answers for it, at the prompt (`a`) or here. An answer
//! holds for the rest of the run.

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use crate::{
	Result,
	loop_v1::{
		tools::permissions::{
			Group, PermissionClass, Rule, SHELL, answer, answered, class_of, class_rule,
			forget, rule_for,
		},
		tui::{
			InlineTui,
			theme::{
				ACCENT_ERR, ACCENT_OK, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED,
				class_color,
			},
		},
	},
};

const USAGE: &str = "/permissions [allow | ask | block] [tool | reads | writes | runs | network | \
all] · /permissions reset";

/// What the words after `/permissions` ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Change {
	Reset,
	Answer {
		group: Group,
		rule: Rule,
	},
	/// Take an answer back, so the group asks again.
	TakeBack(Group),
}

fn parse(arg: &str, tool_names: &[String]) -> std::result::Result<Change, String> {
	let (action, target) = arg
		.trim()
		.split_once(char::is_whitespace)
		.unwrap_or((arg.trim(), ""));
	let action = action.to_ascii_lowercase();
	if matches!(action.as_str(), "reset" | "default") && target.trim().is_empty() {
		return Ok(Change::Reset);
	}
	let target = target.trim();
	if target.is_empty() {
		return Err(format!("usage: {USAGE}"));
	}
	let group = if tool_names.iter().any(|name| name == target) {
		Some(Group::Tool(target.to_string()))
	} else {
		PermissionClass::group(target)
	};
	let Some(group) = group else {
		return Err(format!(
			"nothing to answer for: '{target}' is not a tool here or a class"
		));
	};
	if let Group::Tool(name) = &group
		&& name == SHELL
	{
		return Err(
			"the shell asks every time; a command is arbitrary and cannot be allowed up \
			front"
				.into(),
		);
	}
	match action.as_str() {
		"allow" | "allowed" | "on" | "yes" => Ok(Change::Answer {
			group,
			rule: Rule::Allow,
		}),
		"block" | "blocked" | "off" | "no" | "deny" => Ok(Change::Answer {
			group,
			rule: Rule::Block,
		}),
		"ask" | "asks" | "prompt" => Ok(Change::TakeBack(group)),
		_ => Err(format!("usage: {USAGE}")),
	}
}

/// The tools of one class on one row: the class, the answer that holds for all of them when
/// there is one, and the answer for any tool whose own differs from it.
fn class_row(class: PermissionClass, tools: &[&str]) -> Line<'static> {
	let dim = Style::default().fg(TEXT_DIM);
	let color = class_color(class);
	let mut spans = vec![Span::styled(
		format!("  {:<9} ", class.label()),
		Style::default().fg(color).add_modifier(Modifier::BOLD),
	)];
	let held = class_rule(class);
	if held != Rule::Ask {
		spans.push(Span::styled(
			format!("all {}  ", held.name()),
			Style::default().fg(color),
		));
	}
	for (index, name) in tools.iter().enumerate() {
		if index > 0 {
			spans.push(Span::styled(" · ", dim));
		}
		spans.push(Span::styled(
			(*name).to_string(),
			Style::default().fg(TEXT_BODY),
		));
		// A tool shows only an answer of its own, not the one it shares with its class.
		match (rule_for(name, class), held) {
			(rule, class_rule) if rule == class_rule => {}
			(Rule::Allow, _) => {
				spans.push(Span::styled(" (allowed)", Style::default().fg(ACCENT_OK)))
			}
			(Rule::Block, _) => {
				spans.push(Span::styled(" (blocked)", Style::default().fg(ACCENT_ERR)))
			}
			(Rule::Ask, _) => spans.push(Span::styled(" (asks)", dim)),
		}
	}
	Line::from(spans)
}

/// The table: one row per class over the tools this session offers, the shell, and the answers
/// that hold.
fn build_lines(tool_names: &[String]) -> Vec<Line<'static>> {
	let dim = Style::default().fg(TEXT_DIM);
	let muted = Style::default().fg(TEXT_MUTED);
	let mut lines = vec![Line::from(Span::styled(
		"a tool asks before it runs, until you answer for it",
		dim,
	))];
	for class in [
		PermissionClass::Read,
		PermissionClass::Write,
		PermissionClass::Run,
		PermissionClass::Network,
	] {
		let tools: Vec<&str> = tool_names
			.iter()
			.map(String::as_str)
			.filter(|name| *name != SHELL && class_of(name) == Some(class))
			.collect();
		if !tools.is_empty() {
			lines.push(class_row(class, &tools));
		}
	}
	let other: Vec<&str> = tool_names
		.iter()
		.map(String::as_str)
		.filter(|name| class_of(name).is_none())
		.collect();
	if !other.is_empty() {
		lines.push(class_row(PermissionClass::Write, &other));
		lines.push(Line::from(Span::styled(
			"            from an MCP server: a write, unless the server says it only reads",
			dim,
		)));
	}
	if tool_names.iter().any(|name| name == SHELL) {
		lines.push(Line::from(vec![
			Span::styled(
				"  shell     ",
				Style::default()
					.fg(class_color(PermissionClass::Run))
					.add_modifier(Modifier::BOLD),
			),
			Span::styled(
				"asks every time: y runs it, n or esc refuses it",
				Style::default().fg(TEXT_BODY),
			),
		]));
	}
	let answers = answered();
	let mut spans = vec![Span::styled("  answers   ", dim)];
	if answers.is_empty() {
		spans.push(Span::styled("none yet; every tool asks", muted));
	} else {
		for (index, (name, rule)) in answers.iter().enumerate() {
			if index > 0 {
				spans.push(Span::styled(" · ", dim));
			}
			spans.push(Span::styled(
				format!("{} {name}", rule.label()),
				Style::default().fg(if *rule == Rule::Allow {
					ACCENT_OK
				} else {
					ACCENT_ERR
				}),
			));
		}
	}
	lines.push(Line::from(spans));
	lines.push(Line::from(Span::styled(
		"at the prompt: y once · a always for that tool · n or esc refuse",
		muted,
	)));
	lines.push(Line::from(Span::styled(USAGE, dim)));
	lines
}

fn show(tui: &mut InlineTui, tool_names: &[String]) -> Result<()> {
	tui.commit_system_note("permissions", build_lines(tool_names))
}

pub(super) fn handle_permissions_command(
	raw_arg: &str,
	tui: &mut InlineTui,
	tool_names: &[String],
) -> Result<()> {
	let arg = raw_arg.trim();
	if arg.is_empty() {
		return show(tui, tool_names);
	}
	let note = match parse(arg, tool_names) {
		Ok(change) => {
			let (what, did) = match &change {
				Change::Reset => {
					forget(&Group::All);
					("every tool".to_string(), "asks again".to_string())
				}
				Change::Answer { group, rule } => {
					answer(group, *rule);
					let held = match rule {
						Rule::Allow => "allowed",
						Rule::Block => "blocked",
						Rule::Ask => "asked about",
					};
					(
						describe(group),
						format!("is {held} for the rest of this run"),
					)
				}
				Change::TakeBack(group) => {
					forget(group);
					(describe(group), "asks again".to_string())
				}
			};
			Line::from(vec![
				Span::styled(format!("{what} "), Style::default().fg(TEXT_BRIGHT)),
				Span::styled(did, Style::default().fg(TEXT_BODY)),
			])
		}
		Err(error) => {
			tui.commit_error(&error)?;
			return Ok(());
		}
	};
	tui.commit_system_note("permissions updated", vec![note])?;
	show(tui, tool_names)
}

fn describe(group: &Group) -> String {
	match group {
		Group::Tool(name) => format!("`{name}`"),
		Group::Class(class) => format!("every {} tool", class.label()),
		Group::All => "every tool".to_string(),
	}
}

#[cfg(test)]
mod tests {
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
			parse("allow reads", &tools),
			Ok(Change::Answer {
				group: Group::Class(PermissionClass::Read),
				rule: Rule::Allow
			})
		);
		assert_eq!(
			parse("  BLOCK delete_file ", &tools),
			Ok(Change::Answer {
				group: Group::Tool("delete_file".into()),
				rule: Rule::Block
			})
		);
		assert_eq!(
			parse("ask grep", &tools),
			Ok(Change::TakeBack(Group::Tool("grep".into())))
		);
		assert_eq!(
			parse("off all", &tools),
			Ok(Change::Answer {
				group: Group::All,
				rule: Rule::Block
			})
		);
		assert_eq!(parse("reset", &tools), Ok(Change::Reset));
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
			assert!(error.contains(says), "{words}: {error}");
		}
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
		assert_eq!(text.last().unwrap(), USAGE);
		assert_eq!(lines.len(), 7);
	}
}
