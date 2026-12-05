//! `/skills`: what is installed, where each one came from, and what is loaded this run.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::{
	Result,
	loop_v1::{
		skills,
		tools::workspace::workspace_root,
		tui::{
			InlineTui,
			theme::{ACCENT_ERR, BRAND_CYAN, TEXT_BODY, TEXT_DIM, TEXT_MUTED},
		},
	},
};

pub(super) fn handle_skills_command(tui: &mut InlineTui) -> Result<()> {
	let found = skills::discover(&workspace_root());
	let loaded = skills::loaded_names();
	let mut lines: Vec<Line> = Vec::new();
	for skill in &found.skills {
		let mark = if loaded.contains(&skill.name) {
			" · loaded"
		} else {
			""
		};
		lines.push(Line::from(vec![
			Span::styled("• ", Style::default().fg(BRAND_CYAN)),
			Span::styled(format!("{} ", skill.name), Style::default().fg(TEXT_BODY)),
			Span::styled(
				format!("[{}]{mark}  ", skill.source.label()),
				Style::default().fg(TEXT_DIM),
			),
			Span::styled(skill.description.clone(), Style::default().fg(TEXT_MUTED)),
		]));
	}
	for problem in &found.problems {
		lines.push(Line::from(Span::styled(
			format!("! {problem}"),
			Style::default().fg(ACCENT_ERR),
		)));
	}
	lines.push(Line::from(Span::styled(
		"load one by asking the model, or name it in a task's `skills`; yours live in ~/.config/refinery/skills, a project's in .refinery/skills",
		Style::default().fg(TEXT_DIM),
	)));
	tui.commit_system_note(&format!("skills ({})", found.skills.len()), lines)?;
	Ok(())
}
