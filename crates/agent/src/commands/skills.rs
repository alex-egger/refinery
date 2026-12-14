//! `/skills`: what is installed, where each one came from, and what is loaded this run.

use ratatui::text::Line;

use refinery_base::Result;
use refinery_tools::workspace::workspace_root;
use refinery_tui::FrontEnd;
use refinery_tui::cards::{accent, body, dim, err, muted};

pub(super) fn handle_skills_command(tui: &mut dyn FrontEnd) -> Result<()> {
	let found = refinery_skills::discover(&workspace_root());
	let loaded = refinery_skills::loaded_names();
	let mut lines: Vec<Line> = Vec::new();
	for skill in &found.skills {
		let mark = if loaded.contains(&skill.name) {
			" · loaded"
		} else {
			""
		};
		lines.push(Line::from(vec![
			accent("• "),
			body(format!("{} ", skill.name)),
			dim(format!("[{}]{mark}  ", skill.source.label())),
			muted(skill.description.clone()),
		]));
	}
	for problem in &found.problems {
		lines.push(Line::from(err(format!("! {problem}"))));
	}
	lines.push(Line::from(dim("load one by asking the model, or name it in a task's `skills`; yours live in ~/.config/refinery/skills, a project's in .refinery/skills")));
	tui.commit_system_note(&format!("skills ({})", found.skills.len()), lines)?;
	Ok(())
}
