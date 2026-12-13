//! The skill pack a launch asks for: which installed skills it names, and which tools each
//! skill's method tells its reader to call.

use std::collections::BTreeSet;

use rig::tool::ToolExecutionError;

use super::super::SubagentSpec;

/// The skills a launch loads, and what each one's method tells its reader to call.
pub(super) struct SkillPack {
	/// Names, deduplicated, in the order the spec asked for them.
	pub(super) names: Vec<String>,
	/// Per skill, the native tools its method names.
	pub(super) named_tools: Vec<(String, BTreeSet<&'static str>)>,
}

/// Resolve the requested skills against the installed set. Called before a worker ID, a worktree
/// or a lease is taken, so an unknown name costs nothing.
pub(super) fn resolve(spec: &SubagentSpec) -> Result<SkillPack, ToolExecutionError> {
	let installed = refinery_skills::discover(&refinery_tools::workspace::workspace_root());
	let mut pack = SkillPack {
		names: Vec::new(),
		named_tools: Vec::new(),
	};
	for name in spec
		.skills
		.iter()
		.map(|name| name.trim())
		.filter(|name| !name.is_empty())
	{
		if pack.names.iter().any(|known| known == name) {
			continue;
		}
		let skill = refinery_skills::find(&installed.skills, name).ok_or_else(|| {
			ToolExecutionError::other(refinery_skills::unknown_skill(name, &installed))
		})?;
		let named = skill
			.body()
			.map(|body| refinery_skills::native_tools_named(&body))
			.unwrap_or_default();
		pack.names.push(name.to_string());
		pack.named_tools.push((name.to_string(), named));
	}
	Ok(pack)
}

/// A method may only go to a role that is given what it names: a pack without `csv_profile`
/// cannot run a method built on profiling a table, and the worker would be told to call a tool
/// that answers "withheld by the active role/model tool policy".
pub(super) fn check_named_tools(
	pack: &SkillPack,
	role: &str,
	available: &BTreeSet<String>,
) -> Result<(), ToolExecutionError> {
	for (name, named) in &pack.named_tools {
		let missing: Vec<&str> = named
			.iter()
			.copied()
			.filter(|tool| !available.contains(*tool))
			.collect();
		if !missing.is_empty() {
			let owner = refinery_base::specialist_role_for_skill(name)
				.map(|owner| format!(" Its method belongs to the `{owner}` role."))
				.unwrap_or_default();
			return Err(ToolExecutionError::other(format!(
				"skill `{name}` names tools the `{role}` role is not given: {}.{owner}",
				missing.join(", ")
			)));
		}
	}
	Ok(())
}
