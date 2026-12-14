//! `/permissions`: which tools ask before they run, and answering for them up front.
//!
//! A tool asks every time until the user answers for it, at the prompt (`a`) or here. An answer
//! holds for the rest of the run. `/permissions always <tool>` is the one act that writes
//! something down: the tool is allowed, and kept in the workspace's grant file from one start
//! to the next.

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use refinery_base::Error;
use refinery_base::Result;
use refinery_tools::permissions::{
	Group, PermissionClass, Rule, SHELL, always, answer, answered, class_of, class_rule,
	forget, grants_path, kept, rule_for, take_back, take_back_all,
};
use refinery_tui::cards::{body, bright, err, ok};
use refinery_tui::{
	FrontEnd,
	theme::{ACCENT_ERR, ACCENT_OK, TEXT_DIM, TEXT_MUTED, class_color},
};

const USAGE: &str = "/permissions [allow | ask | block | always] [tool | reads | writes | runs | \
network | all] · /permissions reset";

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
	/// Keep a tool's grant in this workspace: allowed now, and kept from one start to the next.
	Always(Group),
}

fn parse(arg: &str, tool_names: &[String]) -> std::result::Result<Change, Error> {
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
		return Err(format!("usage: {USAGE}").into());
	}
	let group = if tool_names.iter().any(|name| name == target) {
		Some(Group::Tool(target.to_string()))
	} else {
		PermissionClass::group(target)
	};
	let Some(group) = group else {
		return Err(format!(
			"nothing to answer for: '{target}' is not a tool here or a class"
		)
		.into());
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
	if action == "always" && !matches!(group, Group::Tool(_)) {
		return Err(
			"always keeps one tool, by name; answer a class for the run with `allow`".into(),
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
		"always" => Ok(Change::Always(group)),
		_ => Err(format!("usage: {USAGE}").into()),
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
		spans.push(body((*name).to_string()));
		// A tool shows only an answer of its own, not the one it shares with its class.
		match (rule_for(name, class), held) {
			(rule, class_rule) if rule == class_rule => {}
			(Rule::Allow, _) => spans.push(ok(" (allowed)")),
			(Rule::Block, _) => spans.push(err(" (blocked)")),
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
			body("asks every time: y runs it, n or esc refuses it"),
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
	lines.push(kept_line());
	lines.push(Line::from(Span::styled(
		"at the prompt: y once · a always for that tool · n or esc refuse",
		muted,
	)));
	lines.push(Line::from(Span::styled(USAGE, dim)));
	lines
}

/// The grants that are kept, and where: one row, whether the workspace keeps a file at all.
fn kept_line() -> Line<'static> {
	let dim = Style::default().fg(TEXT_DIM);
	let muted = Style::default().fg(TEXT_MUTED);
	let mut spans = vec![Span::styled("  kept      ", dim)];
	match grants_path() {
		Some(path) => {
			let grants = kept();
			if grants.is_empty() {
				spans.push(Span::styled(
					format!(
						"none; `/permissions always <tool>` keeps one in `{}`",
						path.display()
					),
					muted,
				));
			} else {
				for (index, name) in grants.iter().enumerate() {
					if index > 0 {
						spans.push(Span::styled(" · ", dim));
					}
					spans.push(ok(name.clone()));
				}
				spans.push(Span::styled(
					format!("  — always in this workspace, kept in `{}`", path.display()),
					muted,
				));
			}
		}
		None => {
			spans.push(Span::styled(
				"none; this workspace keeps no grant file, so answers hold for this run only",
				muted,
			));
		}
	}
	Line::from(spans)
}

fn show(tui: &mut dyn FrontEnd, tool_names: &[String]) -> Result<()> {
	tui.commit_system_note("permissions", build_lines(tool_names))
}

pub(super) fn handle_permissions_command(
	raw_arg: &str,
	tui: &mut dyn FrontEnd,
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
					// A reset answers every tool again, so nothing stays kept.
					if let Err(error) = take_back_all() {
						tui.commit_error(&format!(
							"every tool asks again, but the kept grants could not be removed \
							 from the grant file: {error}"
						))?;
						return Ok(());
					}
					("every tool".to_string(), "asks again".to_string())
				}
				Change::Answer { group, rule } => {
					answer(group, *rule);
					// An answer that is not an allow takes a kept grant back, so a tool the
					// run has just blocked or returned to asking does not stay kept.
					let removed: Result<()> = match (group, rule) {
						(Group::Tool(name), Rule::Block) => take_back(name),
						(Group::All, Rule::Block) => take_back_all(),
						_ => Ok(()),
					};
					if let Err(error) = removed {
						tui.commit_error(&format!(
							"the answer holds for this run, but the kept grant could not be \
							 removed from the grant file: {error}"
						))?;
						return Ok(());
					}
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
					// A tool taken back, or everything taken back, takes its kept grant with it.
					let removed: Result<()> = match group {
						Group::Tool(name) => take_back(name),
						Group::All => take_back_all(),
						Group::Class(_) => Ok(()),
					};
					if let Err(error) = removed {
						tui.commit_error(&format!(
							"the group asks again, but the kept grant could not be removed \
							 from the grant file: {error}"
						))?;
						return Ok(());
					}
					(describe(group), "asks again".to_string())
				}
				Change::Always(group) => {
					let Group::Tool(name) = group else {
						// parse only ever builds one for a tool.
						unreachable!("always is only parsed for a tool")
					};
					match always(name) {
						Ok(()) => (describe(group), kept_where()),
						Err(error) => {
							tui.commit_error(&format!(
								"{name} is allowed for the rest of this run, but it could not \
								 be kept: {error}"
							))?;
							return Ok(());
						}
					}
				}
			};
			Line::from(vec![bright(format!("{what} ")), body(did)])
		}
		Err(error) => {
			tui.commit_error(&error.to_string())?;
			return Ok(());
		}
	};
	tui.commit_system_note("permissions updated", vec![note])?;
	show(tui, tool_names)
}

/// Where the kept grant lives, in the sentence the command says back: the grant file when the
/// workspace keeps one, and the truth that it will not be kept when it does not.
fn kept_where() -> String {
	match grants_path() {
		Some(path) => format!(
			"is allowed, always in this workspace; kept in `{}`",
			path.display()
		),
		None => "is allowed for the rest of this run; this workspace keeps no grant file, so \
			 the grant will not be kept"
			.to_string(),
	}
}

fn describe(group: &Group) -> String {
	match group {
		Group::Tool(name) => format!("`{name}`"),
		Group::Class(class) => format!("every {} tool", class.label()),
		Group::All => "every tool".to_string(),
	}
}

#[cfg(test)]
mod tests;
