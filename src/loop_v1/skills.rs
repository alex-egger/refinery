//! Skills: folders of instructions the model loads when a task calls for one.
//!
//! A skill is a folder with a `SKILL.md`: two frontmatter lines, `name` and `description`, then
//! the method, plus optional scripts and references. Three sources, each taking a name over
//! from the one before: the skills compiled into the binary, `~/.config/refinery/skills/`, and
//! `<workspace>/.refinery/skills/`.

use std::{
	collections::BTreeMap,
	io::Read,
	path::{Component, Path, PathBuf},
	sync::{LazyLock, RwLock, RwLockWriteGuard},
};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::loop_v1::tools::workspace::{
	MAX_TOOL_FILE_BYTES, is_secret_path, read_bounded_utf8,
};

pub(crate) const MAX_SKILLS: usize = 64;
const MAX_NAME_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 1_000;
/// A skill's instructions, whole. Past it the skill is refused: it would not fit a prompt.
const MAX_BODY_BYTES: u64 = 32 * 1024;
/// How much of a `SKILL.md` is read to learn its name and description.
const MAX_META_BYTES: u64 = 64 * 1024;
/// How much of a description the prompt's index carries.
const INDEX_DESCRIPTION_CHARS: usize = 120;
/// Files beside the method that one `load` lists.
const MAX_LISTED_FILES: usize = 40;
/// The file that makes a folder a skill.
const SKILL_FILE: &str = "SKILL.md";

/// The skills compiled into the binary, as `(name, SKILL.md)`.
pub(crate) const DATA_ANALYSIS: &str = include_str!("../../skills/data-analysis/SKILL.md");
pub(crate) const QUANT_RESEARCH: &str = include_str!("../../skills/quant-research/SKILL.md");
pub(crate) const OSINT_METHOD: &str = include_str!("../../skills/osint-method/SKILL.md");
pub(crate) const DEFENSE_ANALYSIS: &str =
	include_str!("../../skills/defense-analysis/SKILL.md");
pub(crate) const CYBER_REVIEW: &str = include_str!("../../skills/cyber-review/SKILL.md");
pub(crate) const DRONE_ANALYSIS: &str = include_str!("../../skills/drone-analysis/SKILL.md");
pub(crate) const PRODUCTION_ANALYSIS: &str =
	include_str!("../../skills/production-analysis/SKILL.md");
pub(crate) const HARDWARE_DESIGN: &str = include_str!("../../skills/hardware-design/SKILL.md");
pub(crate) const GEOPOLITICAL_ANALYSIS: &str =
	include_str!("../../skills/geopolitical-analysis/SKILL.md");
pub(crate) const LEGAL_ANALYSIS: &str = include_str!("../../skills/legal-analysis/SKILL.md");
pub(crate) const CFO_STRATEGY: &str = include_str!("../../skills/cfo-strategy/SKILL.md");
pub(crate) const COLLECTION: &str = include_str!("../../skills/collection/SKILL.md");
pub(crate) const MISSILE_ANALYSIS: &str =
	include_str!("../../skills/missile-analysis/SKILL.md");
pub(crate) const DEFENSE_INDUSTRY: &str =
	include_str!("../../skills/defense-industry/SKILL.md");
pub(crate) const LOITERING_MUNITIONS: &str =
	include_str!("../../skills/loitering-munitions/SKILL.md");
pub(crate) const HUNTER_SEEKER: &str = include_str!("../../skills/hunter-seeker/SKILL.md");
pub(crate) const AERIAL_PLATFORMS: &str =
	include_str!("../../skills/aerial-platforms/SKILL.md");
pub(crate) const MARITIME_ANALYSIS: &str =
	include_str!("../../skills/maritime-analysis/SKILL.md");
pub(crate) const COUNTERAIR_ANALYSIS: &str =
	include_str!("../../skills/counterair-analysis/SKILL.md");
pub(crate) const LAND_WARFARE_ANALYSIS: &str =
	include_str!("../../skills/land-warfare-analysis/SKILL.md");
pub(crate) const ISR_ANALYSIS: &str = include_str!("../../skills/isr-analysis/SKILL.md");
pub(crate) const CI_ANALYSIS: &str = include_str!("../../skills/ci-analysis/SKILL.md");
pub(crate) const LOGISTICS_ANALYSIS: &str =
	include_str!("../../skills/logistics-analysis/SKILL.md");
pub(crate) const INFRASTRUCTURE_ANALYSIS: &str =
	include_str!("../../skills/infrastructure-analysis/SKILL.md");
pub(crate) const DEFENSIVE_SYSTEMS: &str =
	include_str!("../../skills/defensive-systems/SKILL.md");
pub(crate) const RADAR_ANALYSIS: &str = include_str!("../../skills/radar-analysis/SKILL.md");
pub(crate) const SONAR_ANALYSIS: &str = include_str!("../../skills/sonar-analysis/SKILL.md");
pub(crate) const LOW_OBSERVABLES: &str = include_str!("../../skills/low-observables/SKILL.md");
pub(crate) const RUST_REVIEW: &str = include_str!("../../skills/rust-review/SKILL.md");
pub(crate) const PYTHON_REVIEW: &str = include_str!("../../skills/python-review/SKILL.md");
pub(crate) const SMALL_ARMS_ANALYSIS: &str =
	include_str!("../../skills/small-arms-analysis/SKILL.md");
pub(crate) const MUNITIONS_ANALYSIS: &str =
	include_str!("../../skills/munitions-analysis/SKILL.md");
pub(crate) const TACTICS_ANALYSIS: &str =
	include_str!("../../skills/tactics-analysis/SKILL.md");
pub(crate) const AEROSPACE_ENGINEERING: &str =
	include_str!("../../skills/aerospace-engineering/SKILL.md");
pub(crate) const KILL_CHAIN_ANALYSIS: &str =
	include_str!("../../skills/kill-chain-analysis/SKILL.md");
pub(crate) const BUILD_CHAIN_ANALYSIS: &str =
	include_str!("../../skills/build-chain-analysis/SKILL.md");
pub(crate) const ARSENAL_OS_ANALYSIS: &str =
	include_str!("../../skills/arsenal-os-analysis/SKILL.md");
pub(crate) const INCENTIVES_ANALYSIS: &str =
	include_str!("../../skills/incentives-analysis/SKILL.md");
pub(crate) const FIRST_PRINCIPLES_ENGINEERING: &str =
	include_str!("../../skills/first-principles-engineering/SKILL.md");
/// No role carries this one. A specialist loads it when it meets a justification book.
pub(crate) const BUDGET_WALK: &str = include_str!("../../skills/budget-walk/SKILL.md");
/// No role carries this one. A side of a wargame loads it when its scenario names it, and it is
/// how a move is argued: intent, argument, action, outcome claimed, and the assumption beneath.
pub(crate) const MATRIX_GAME: &str = include_str!("../../skills/matrix-game/SKILL.md");

pub(crate) const BUILTINS: &[(&str, &str)] = &[
	("data-analysis", DATA_ANALYSIS),
	("quant-research", QUANT_RESEARCH),
	("osint-method", OSINT_METHOD),
	("defense-analysis", DEFENSE_ANALYSIS),
	("cyber-review", CYBER_REVIEW),
	("drone-analysis", DRONE_ANALYSIS),
	("production-analysis", PRODUCTION_ANALYSIS),
	("hardware-design", HARDWARE_DESIGN),
	("geopolitical-analysis", GEOPOLITICAL_ANALYSIS),
	("legal-analysis", LEGAL_ANALYSIS),
	("cfo-strategy", CFO_STRATEGY),
	("collection", COLLECTION),
	("missile-analysis", MISSILE_ANALYSIS),
	("defense-industry", DEFENSE_INDUSTRY),
	("loitering-munitions", LOITERING_MUNITIONS),
	("hunter-seeker", HUNTER_SEEKER),
	("aerial-platforms", AERIAL_PLATFORMS),
	("maritime-analysis", MARITIME_ANALYSIS),
	("counterair-analysis", COUNTERAIR_ANALYSIS),
	("land-warfare-analysis", LAND_WARFARE_ANALYSIS),
	("isr-analysis", ISR_ANALYSIS),
	("ci-analysis", CI_ANALYSIS),
	("logistics-analysis", LOGISTICS_ANALYSIS),
	("infrastructure-analysis", INFRASTRUCTURE_ANALYSIS),
	("defensive-systems", DEFENSIVE_SYSTEMS),
	("radar-analysis", RADAR_ANALYSIS),
	("sonar-analysis", SONAR_ANALYSIS),
	("low-observables", LOW_OBSERVABLES),
	("rust-review", RUST_REVIEW),
	("python-review", PYTHON_REVIEW),
	("small-arms-analysis", SMALL_ARMS_ANALYSIS),
	("munitions-analysis", MUNITIONS_ANALYSIS),
	("tactics-analysis", TACTICS_ANALYSIS),
	("aerospace-engineering", AEROSPACE_ENGINEERING),
	("kill-chain-analysis", KILL_CHAIN_ANALYSIS),
	("build-chain-analysis", BUILD_CHAIN_ANALYSIS),
	("arsenal-os-analysis", ARSENAL_OS_ANALYSIS),
	("incentives-analysis", INCENTIVES_ANALYSIS),
	("first-principles-engineering", FIRST_PRINCIPLES_ENGINEERING),
	("budget-walk", BUDGET_WALK),
	("matrix-game", MATRIX_GAME),
];

/// A built-in skill's `SKILL.md`, by name.
pub(crate) fn builtin(name: &str) -> Option<&'static str> {
	BUILTINS
		.iter()
		.find(|(known, _)| *known == name)
		.map(|(_, text)| *text)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Source {
	/// Compiled into the binary.
	Builtin,
	/// `~/.config/refinery/skills/<name>/`.
	User,
	/// `<workspace>/.refinery/skills/<name>/`.
	Workspace,
}

impl Source {
	pub(crate) fn label(self) -> &'static str {
		match self {
			Self::Builtin => "built-in",
			Self::User => "user",
			Self::Workspace => "workspace",
		}
	}
}

/// A `SKILL.md` read into its parts. `body` is everything after the frontmatter.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SkillFile<'a> {
	pub name: String,
	pub description: String,
	pub body: &'a str,
}

fn cut(text: &str, max_chars: usize) -> String {
	if text.chars().count() <= max_chars {
		text.to_string()
	} else {
		let mut cut: String = text.chars().take(max_chars).collect();
		cut.push('…');
		cut
	}
}

/// What a skill is called: what a folder, a `name:` line and a task's `skills` list agree on.
fn valid_name(name: &str) -> bool {
	!name.is_empty()
		&& name.len() <= MAX_NAME_CHARS
		&& name
			.chars()
			.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
}

/// Read a `SKILL.md`: a `---` line, `name:` and `description:` lines, a `---` line, then the method.
pub(crate) fn parse_skill(text: &str) -> Result<SkillFile<'_>, String> {
	let mut lines = text.split_inclusive('\n');
	let Some(first) = lines.next() else {
		return Err(format!("a {SKILL_FILE} starts with a `---` line"));
	};
	if first.trim() != "---" {
		return Err(format!("a {SKILL_FILE} starts with a `---` line"));
	}
	let (mut name, mut description) = (String::new(), String::new());
	// Counted from the start of `text`, so the body can be cut out of it.
	let mut offset = first.len();
	let mut closed = None;
	for line in lines {
		if line.trim() == "---" {
			closed = Some(offset + line.len());
			break;
		}
		offset += line.len();
		if let Some((key, value)) = line.split_once(':') {
			let value = value.trim().trim_matches(['"', '\'']).trim();
			match key.trim() {
				"name" => name = value.to_string(),
				"description" => description = value.to_string(),
				_ => {}
			}
		}
	}
	let body = closed
		.map(|end| text[end..].trim_start_matches(['\r', '\n']))
		.ok_or("the frontmatter never closes with `---`")?;
	if !valid_name(&name) {
		return Err(format!(
			"`{name}` is not a skill name: 1..={MAX_NAME_CHARS} of a-z, 0-9, `-` and `_`"
		));
	}
	if description.is_empty() {
		return Err(format!("skill `{name}` has no description"));
	}
	Ok(SkillFile {
		name,
		description: cut(&description, MAX_DESCRIPTION_CHARS),
		body,
	})
}

/// One installed skill.
#[derive(Debug, Clone)]
pub(crate) struct Skill {
	pub name: String,
	pub description: String,
	pub source: Source,
	/// The skill's folder; `None` for one compiled into the binary.
	pub dir: Option<PathBuf>,
}

impl Skill {
	/// The whole `SKILL.md`: embedded, or read from the folder within the size cap.
	fn text(&self) -> Result<String, ToolExecutionError> {
		match &self.dir {
			Some(dir) => read_bounded_utf8(&dir.join(SKILL_FILE), MAX_BODY_BYTES),
			None => builtin(&self.name).map(str::to_string).ok_or_else(|| {
				ToolExecutionError::other(format!("built-in skill `{}` is missing", self.name))
			}),
		}
	}

	pub(crate) fn body(&self) -> Result<String, ToolExecutionError> {
		parse_skill(&self.text()?)
			.map(|file| file.body.to_string())
			.map_err(ToolExecutionError::other)
	}

	/// Where the skill comes from, as a person reads it: a folder, or "built in".
	pub(crate) fn origin(&self) -> String {
		match &self.dir {
			Some(dir) => dir.display().to_string(),
			None => "built in".to_string(),
		}
	}

	/// The files beside the method, by path relative to the skill's folder.
	pub(crate) fn files(&self) -> Vec<String> {
		let Some(root) = &self.dir else {
			return Vec::new();
		};
		let mut files = Vec::new();
		let mut stack = vec![(root.clone(), 0usize)];
		while let Some((dir, depth)) = stack.pop() {
			let Ok(entries) = std::fs::read_dir(&dir) else {
				continue;
			};
			for entry in entries.flatten() {
				let path = entry.path();
				// A link can leave the folder, where this skill may not read.
				if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
					continue;
				}
				if path
					.file_name()
					.and_then(|name| name.to_str())
					.is_none_or(|name| name.starts_with('.'))
				{
					continue;
				}
				if path.is_dir() {
					if depth < 2 {
						stack.push((path, depth + 1));
					}
					continue;
				}
				if depth == 0
					&& path.file_name().and_then(|name| name.to_str()) == Some(SKILL_FILE)
				{
					continue;
				}
				if let Ok(relative) = path.strip_prefix(root)
					&& files.len() < MAX_LISTED_FILES
				{
					files.push(slashes(relative));
				}
			}
		}
		files.sort();
		files
	}

	/// One text file from inside the skill's folder, and only from there.
	pub(crate) fn read(&self, relative: &str) -> Result<String, ToolExecutionError> {
		let Some(root) = &self.dir else {
			return Err(ToolExecutionError::other(format!(
				"`{}` is built in and has no files beyond its text",
				self.name
			)));
		};
		let relative = relative.trim();
		if Path::new(relative)
			.components()
			.any(|component| !matches!(component, Component::Normal(_)))
		{
			return Err(ToolExecutionError::other(
				"path must be a file inside the skill's folder, such as scripts/profile.py",
			));
		}
		let file = root.join(relative);
		if is_secret_path(&file) {
			return Err(ToolExecutionError::other(format!(
				"refused: `{relative}` looks like a credentials file"
			)));
		}
		let Ok(file) = file.canonicalize() else {
			return Err(ToolExecutionError::other(format!(
				"`{relative}` is not in this skill"
			)));
		};
		let root = root.canonicalize().unwrap_or_else(|_| root.clone());
		if !file.starts_with(&root) || !file.is_file() {
			return Err(ToolExecutionError::other(format!(
				"refused: `{relative}` is not a file inside the skill's folder"
			)));
		}
		read_bounded_utf8(&file, MAX_TOOL_FILE_BYTES)
	}
}

/// A path as the model reads it: forward slashes on every platform, the way an anchor is written.
fn slashes(path: &Path) -> String {
	#[cfg(windows)]
	{
		path.to_string_lossy().replace('\\', "/")
	}
	#[cfg(not(windows))]
	{
		path.display().to_string()
	}
}

/// What is installed, and what could not be read as a skill.
#[derive(Debug, Default)]
pub(crate) struct Discovery {
	/// By name, at most [`MAX_SKILLS`].
	pub skills: Vec<Skill>,
	/// Folders with a `SKILL.md` that would not read as one.
	pub problems: Vec<String>,
}

/// The first `max` bytes of `path`, as text.
fn read_head(path: &Path, max: u64) -> std::io::Result<String> {
	let file = std::fs::File::open(path)?;
	let mut bytes = Vec::new();
	file.take(max).read_to_end(&mut bytes)?;
	Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Every skill in reach of `workspace`: the built-ins, the user's, then the workspace's, each
/// later source taking a name over.
pub(crate) fn discover(workspace: &Path) -> Discovery {
	discover_in(
		workspace,
		crate::loop_v1::dotenv::user_config_dir().map(|dir| dir.join("skills")),
	)
}

/// [`discover`] with the user's folder named, so a test can supply its own.
pub(crate) fn discover_in(workspace: &Path, user_dir: Option<PathBuf>) -> Discovery {
	let mut by_name: BTreeMap<String, Skill> = BTreeMap::new();
	let mut problems = Vec::new();
	for (name, text) in BUILTINS {
		match parse_skill(text) {
			Ok(file) => {
				by_name.insert(
					file.name.to_string(),
					Skill {
						name: file.name.to_string(),
						description: file.description.to_string(),
						source: Source::Builtin,
						dir: None,
					},
				);
			}
			Err(error) => problems.push(format!("built-in `{name}`: {error}")),
		}
	}
	for (source, root) in [
		(Source::User, user_dir),
		(
			Source::Workspace,
			Some(workspace.join(".refinery").join("skills")),
		),
	] {
		let Some(root) = root else {
			continue;
		};
		let Ok(entries) = std::fs::read_dir(&root) else {
			continue;
		};
		for entry in entries.flatten() {
			let dir = entry.path();
			let path = dir.join(SKILL_FILE);
			if !path.is_file() {
				continue;
			}
			match read_head(&path, MAX_META_BYTES)
				.map_err(|error| error.to_string())
				.and_then(|head| {
					parse_skill(&head)
						.map(|file| (file.name.to_string(), file.description.to_string()))
				}) {
				Ok((name, description)) => {
					by_name.insert(
						name.clone(),
						Skill {
							name,
							description,
							source,
							dir: Some(dir),
						},
					);
				}
				Err(error) => problems.push(format!("{}: {error}", slashes(&path))),
			}
		}
	}
	let mut skills: Vec<Skill> = by_name.into_values().collect();
	if skills.len() > MAX_SKILLS {
		problems.push(format!(
			"{} skills installed; the {}th by name and the rest are ignored",
			skills.len(),
			MAX_SKILLS + 1
		));
		skills.truncate(MAX_SKILLS);
	}
	Discovery { skills, problems }
}

pub(crate) fn find<'a>(skills: &'a [Skill], name: &str) -> Option<&'a Skill> {
	skills.iter().find(|skill| skill.name == name)
}

/// Why a name is not a skill, and what is.
pub(crate) fn unknown_skill(name: &str, discovery: &Discovery) -> String {
	let installed = if discovery.skills.is_empty() {
		"(none)".to_string()
	} else {
		discovery
			.skills
			.iter()
			.map(|skill| skill.name.as_str())
			.collect::<Vec<_>>()
			.join(", ")
	};
	format!("unknown skill `{name}`; installed: {installed}")
}

// ---------------------------------------------------------------------------------------
// What the run has loaded
// ---------------------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Loaded {
	/// In the order they were loaded.
	names: Vec<String>,
	/// A skill was loaded since the agent was last built.
	rebuild: bool,
}

static LOADED: LazyLock<RwLock<Loaded>> = LazyLock::new(|| RwLock::new(Loaded::default()));

fn loaded() -> RwLockWriteGuard<'static, Loaded> {
	LOADED.write().unwrap_or_else(|error| error.into_inner())
}

pub(crate) fn loaded_names() -> Vec<String> {
	LOADED
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.names
		.clone()
}

/// Remember `skill` as loaded, and ask for the agent to be built again so its instructions carry it.
pub(crate) fn mark_loaded(skill: &Skill) {
	let mut state = loaded();
	if !state.names.iter().any(|name| name == &skill.name) {
		state.names.push(skill.name.clone());
	}
	state.rebuild = true;
}

/// Whether a skill was loaded since the agent was last built.
pub(crate) fn rebuild_requested() -> bool {
	LOADED
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.rebuild
}

/// Take the request; the caller is about to build the agent again.
pub(crate) fn take_rebuild_request() -> bool {
	std::mem::take(&mut loaded().rebuild)
}

/// A skill that was loaded and then removed from the disk is not carried any more.
fn forget_missing(skills: &[Skill]) {
	loaded().names.retain(|name| find(skills, name).is_some());
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
	*loaded() = Loaded::default();
}

/// The part of the system prompt about skills: an index of what is installed, then the methods
/// loaded this run.
pub(crate) fn prompt_section(workspace: &Path) -> String {
	prompt_section_in(
		workspace,
		crate::loop_v1::dotenv::user_config_dir().map(|dir| dir.join("skills")),
	)
}

/// [`prompt_section`] with the user's folder named, so a test can supply its own.
pub(crate) fn prompt_section_in(workspace: &Path, user_dir: Option<PathBuf>) -> String {
	let discovery = discover_in(workspace, user_dir);
	if discovery.skills.is_empty() {
		return String::new();
	}
	forget_missing(&discovery.skills);
	let loaded = loaded_names();
	let mut out = String::from(
		"\n\n---\n# Skills\nMethods for kinds of work, loaded with `skill` (action: 'load') before a task they fit. A loaded skill stays in these instructions until refinery closes.\n",
	);
	for skill in &discovery.skills {
		let mark = if loaded.contains(&skill.name) {
			" (loaded)"
		} else {
			""
		};
		out.push_str(&format!(
			"- {}{mark} — {}\n",
			skill.name,
			cut(&skill.description, INDEX_DESCRIPTION_CHARS)
		));
	}
	for skill in discovery
		.skills
		.iter()
		.filter(|skill| loaded.contains(&skill.name))
	{
		match skill.body() {
			Ok(body) => out.push_str(&format!("\n## Loaded skill: {}\n{body}\n", skill.name)),
			Err(error) => out.push_str(&format!(
				"\n## Loaded skill: {}\n(it could not be read: {error})\n",
				skill.name
			)),
		}
	}
	out
}

/// The methods of `names` in order, for a subagent's instructions; `Err` names the first that
/// is not installed.
pub(crate) fn bodies(workspace: &Path, names: &[String]) -> Result<String, String> {
	bodies_in(
		workspace,
		crate::loop_v1::dotenv::user_config_dir().map(|dir| dir.join("skills")),
		names,
	)
}

/// [`bodies`] with the user's folder named, so a test can supply its own.
pub(crate) fn bodies_in(
	workspace: &Path,
	user_dir: Option<PathBuf>,
	names: &[String],
) -> Result<String, String> {
	let discovery = discover_in(workspace, user_dir);
	let mut out = String::new();
	for name in names {
		let skill =
			find(&discovery.skills, name).ok_or_else(|| unknown_skill(name, &discovery))?;
		out.push_str(&format!(
			"\n\n# Skill: {name}\n{}\n",
			skill
				.body()
				.map_err(|error| format!("skill `{name}`: {error}"))?
		));
	}
	Ok(out)
}

// ---------------------------------------------------------------------------------------
// The tool
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct SkillArgs {
	/// `list` (the default), `load`, or `read`.
	#[serde(default)]
	pub action: Option<String>,
	/// The skill's name, for `load` and `read`.
	#[serde(default)]
	pub name: Option<String>,
	/// A file inside the skill's folder, for `read`: `scripts/profile.py`.
	#[serde(default)]
	pub path: Option<String>,
}

pub struct SkillTool;

impl Tool for SkillTool {
	const NAME: &'static str = "skill";
	type Error = ToolExecutionError;
	type Args = SkillArgs;
	type Output = String;

	fn description(&self) -> String {
		"Skills on this machine: methods for kinds of work. `list` names them, `load` puts one into your instructions, `read` opens a file beside it."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"action":{"type":"string","enum":["list","load","read"],"description":"Default list"},
			"name":{"type":"string","description":"Skill name, for load and read"},
			"path":{"type":"string","description":"File inside the skill's folder, for read"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		exec_in(
			args,
			&crate::loop_v1::tools::workspace::workspace_root(),
			crate::loop_v1::dotenv::user_config_dir().map(|dir| dir.join("skills")),
		)
	}
}

/// The tool's answer for `workspace`, with the user's skills folder named.
pub(crate) fn exec_in(
	args: SkillArgs,
	workspace: &Path,
	user_dir: Option<PathBuf>,
) -> Result<String, ToolExecutionError> {
	let action = args.action.as_deref().map(str::trim).unwrap_or("list");
	let discovery = discover_in(workspace, user_dir);
	match action {
		"" | "list" => {
			let mut out = format!("skill: {} installed\n", discovery.skills.len());
			let loaded = loaded_names();
			for skill in &discovery.skills {
				let mark = if loaded.contains(&skill.name) {
					" (loaded)"
				} else {
					""
				};
				out.push_str(&format!(
					"- {} [{}]{} — {}\n",
					skill.name,
					skill.source.label(),
					mark,
					skill.description
				));
			}
			for problem in &discovery.problems {
				out.push_str(&format!("! {problem}\n"));
			}
			if discovery.skills.is_empty() {
				out.push_str(
					"(none; one is a folder with a SKILL.md under .refinery/skills/)\n",
				);
			}
			Ok(out)
		}
		"load" => {
			let name = required(&args.name, "load needs the skill's `name`")?;
			let skill = find(&discovery.skills, name)
				.ok_or_else(|| ToolExecutionError::other(unknown_skill(name, &discovery)))?;
			let body = skill.body()?;
			mark_loaded(skill);
			let files = skill.files();
			let beside = if files.is_empty() {
				String::new()
			} else {
				format!(
					"\nfiles beside it (read with action 'read'): {}\n",
					files.join(", ")
				)
			};
			Ok(format!(
				"skill: loaded `{}` ({}: {}). It is below for the rest of this turn, and in your instructions from your next turn.\n\n# Skill: {}\n{}\n{}{beside}",
				skill.name,
				skill.source.label(),
				skill.origin(),
				skill.name,
				skill.description,
				body
			))
		}
		"read" => {
			let name = required(&args.name, "read needs the skill's `name`")?;
			let path = required(&args.path, "read needs the file's `path`")?;
			let skill = find(&discovery.skills, name)
				.ok_or_else(|| ToolExecutionError::other(unknown_skill(name, &discovery)))?;
			let text = skill.read(path)?;
			Ok(format!("skill: {name}/{path}\n{text}"))
		}
		other => Err(ToolExecutionError::other(format!(
			"action must be list, load or read, not `{other}`"
		))),
	}
}

fn required<'a>(
	value: &'a Option<String>,
	message: &str,
) -> Result<&'a str, ToolExecutionError> {
	value
		.as_deref()
		.map(str::trim)
		.filter(|value| !value.is_empty())
		.ok_or_else(|| ToolExecutionError::other(message.to_string()))
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Without the user's own skills folder, so a developer's skills never leak into a test.
	fn exec_with(args: SkillArgs, workspace: &Path) -> Result<String, ToolExecutionError> {
		exec_in(args, workspace, None)
	}

	fn section(workspace: &Path) -> String {
		prompt_section_in(workspace, None)
	}

	fn bodies_of(workspace: &Path, names: &[String]) -> Result<String, String> {
		bodies_in(workspace, None, names)
	}

	static TAKE_TURNS: std::sync::Mutex<()> = std::sync::Mutex::new(());

	/// The loaded set is one table for the whole process, so the tests that change it take turns.
	fn turn() -> std::sync::MutexGuard<'static, ()> {
		TAKE_TURNS.lock().unwrap_or_else(|error| error.into_inner())
	}

	struct Temp(PathBuf);

	impl Temp {
		fn new(tag: &str) -> Self {
			static NEXT: std::sync::atomic::AtomicUsize =
				std::sync::atomic::AtomicUsize::new(0);
			let dir = std::env::temp_dir().join(format!(
				"refinery-skills-{tag}-{}-{}",
				std::process::id(),
				NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
			));
			std::fs::create_dir_all(&dir).expect("temp dir");
			Temp(dir)
		}

		fn write(&self, relative: &str, text: &str) -> PathBuf {
			let path = self.0.join(relative);
			std::fs::create_dir_all(path.parent().unwrap()).unwrap();
			std::fs::write(&path, text).unwrap();
			path
		}
	}

	impl Drop for Temp {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	const RELEASE: &str = "---\nname: release-checklist\ndescription: What to run before a release.\n---\n# Release\n\nRun the gate.\n";

	#[test]
	fn skill_files_parse_and_bad_ones_say_why() {
		for (name, text) in BUILTINS {
			let parsed = parse_skill(text).unwrap_or_else(|error| panic!("{name}: {error}"));
			assert_eq!(parsed.name, *name);
			assert!(parsed.body.starts_with('#'), "{name}");
			assert!(parsed.description.len() > 40, "{name}");
			assert!(!parsed.body.contains("description:"));
		}
		let parsed = parse_skill(RELEASE).unwrap();
		assert_eq!(parsed.body, "# Release\n\nRun the gate.\n");
		assert_eq!(
			parse_skill(
				"---\r\nname: 'a'\r\ndescription: \"Quoted, with: colon\"\r\n---\r\nBody\r\n"
			)
			.unwrap()
			.description,
			"Quoted, with: colon"
		);
		for (text, why) in [
			("# no frontmatter\n", "starts with"),
			("---\nname: a\ndescription: x\n", "never closes"),
			("---\ndescription: no name\n---\n", "not a skill name"),
			(
				"---\nname: Not-A-Name\ndescription: x\n---\n",
				"not a skill name",
			),
			("---\nname: ok\n---\n", "no description"),
		] {
			let error = parse_skill(text).expect_err(text);
			assert!(error.contains(why), "{text:?} gave {error:?}");
		}
	}

	#[cfg(windows)]
	#[test]
	fn a_path_the_model_reads_is_written_with_forward_slashes() {
		// The file list and the problem lines name a path the model can hand back to `skill read`.
		assert_eq!(
			slashes(Path::new(r"C:\work\.refinery\skills\a\SKILL.md")),
			"C:/work/.refinery/skills/a/SKILL.md"
		);
	}

	#[test]
	fn later_sources_take_a_name_over_and_broken_folders_are_reported() {
		let workspace = Temp::new("precedence");
		let user = Temp::new("precedence-user");
		user.write(
			"quant-research/SKILL.md",
			"---\nname: quant-research\ndescription: Mine, at home.\n---\nMine.\n",
		);
		workspace.write(
			".refinery/skills/quant-research/SKILL.md",
			"---\nname: quant-research\ndescription: This project's way.\n---\nOurs.\n",
		);
		workspace.write(".refinery/skills/release-checklist/SKILL.md", RELEASE);
		workspace.write(
			".refinery/skills/broken/SKILL.md",
			"---\nname: broken\n---\n",
		);
		workspace.write(
			".refinery/skills/not-a-skill/readme.txt",
			"no SKILL.md here",
		);

		let found = discover_in(&workspace.0, Some(user.0.clone()));
		let names: Vec<&str> = found
			.skills
			.iter()
			.map(|skill| skill.name.as_str())
			.collect();
		// Every built-in by name, and the workspace's beside them.
		let mut expected: Vec<&str> = BUILTINS.iter().map(|(name, _)| *name).collect();
		expected.push("release-checklist");
		expected.sort_unstable();
		assert_eq!(names, expected);
		let quant = find(&found.skills, "quant-research").unwrap();
		assert_eq!(quant.source, Source::Workspace);
		assert_eq!(quant.body().unwrap(), "Ours.\n");
		assert_eq!(
			find(&found.skills, "release-checklist").unwrap().source,
			Source::Workspace
		);
		assert_eq!(
			find(&found.skills, "data-analysis").unwrap().source,
			Source::Builtin
		);
		assert_eq!(found.problems.len(), 1, "{:?}", found.problems);
		assert!(
			found.problems[0].contains("broken/SKILL.md: skill `broken` has no description"),
			"{}",
			found.problems[0]
		);

		let only_user = discover_in(&workspace.0.join("elsewhere"), Some(user.0.clone()));
		assert_eq!(
			find(&only_user.skills, "quant-research")
				.unwrap()
				.body()
				.unwrap(),
			"Mine.\n"
		);
		assert!(find(&only_user.skills, "release-checklist").is_none());
	}

	#[test]
	fn read_stays_inside_the_skill_folder() {
		let workspace = Temp::new("confine");
		workspace.write(".refinery/skills/release-checklist/SKILL.md", RELEASE);
		workspace.write(
			".refinery/skills/release-checklist/scripts/check.sh",
			"cargo test\n",
		);
		workspace.write(
			".refinery/skills/release-checklist/references/notes.md",
			"notes\n",
		);
		workspace.write(".refinery/skills/release-checklist/.env", "SECRET=1\n");
		let outside = workspace.write("secret.txt", "outside\n");
		#[cfg(unix)]
		std::os::unix::fs::symlink(
			&outside,
			workspace
				.0
				.join(".refinery/skills/release-checklist/escape.txt"),
		)
		.unwrap();

		let found = discover_in(&workspace.0, None);
		let skill = find(&found.skills, "release-checklist").unwrap();
		assert_eq!(skill.files(), ["references/notes.md", "scripts/check.sh"]);
		assert_eq!(skill.read("scripts/check.sh").unwrap(), "cargo test\n");
		assert_eq!(
			skill
				.read("references/../references/notes.md")
				.unwrap_err()
				.to_string(),
			"path must be a file inside the skill's folder, such as scripts/profile.py"
		);
		for (path, why) in [
			("../secret.txt", "must be a file inside"),
			("/etc/hosts", "must be a file inside"),
			(".env", "credentials file"),
		] {
			let error = skill.read(path).unwrap_err().to_string();
			assert!(error.contains(why), "{path} gave {error}");
		}
		#[cfg(unix)]
		assert!(
			skill
				.read("escape.txt")
				.unwrap_err()
				.to_string()
				.contains("not a file inside"),
			"a link out of the folder is refused"
		);
		assert!(
			skill
				.read("missing.txt")
				.unwrap_err()
				.to_string()
				.contains("is not in this skill")
		);
		let builtin_skill = find(&found.skills, "data-analysis").unwrap();
		assert!(builtin_skill.files().is_empty());
		assert!(builtin_skill.read("x").is_err());
	}

	#[test]
	fn loading_keeps_the_run_state_and_the_prompt_follows() {
		let _guard = turn();
		reset_for_tests();
		let workspace = Temp::new("loaded");
		workspace.write(".refinery/skills/release-checklist/SKILL.md", RELEASE);
		// With nothing of the user's or the workspace's, the index still lists what is built in.
		let bare = section(&Temp::new("loaded-empty").0);
		assert!(bare.contains("- quant-research — "), "{bare}");
		assert!(!bare.contains("Loaded skill"));
		assert!(!bare.contains("release-checklist"));

		let text = section(&workspace.0);
		assert!(text.contains("# Skills\n"));
		assert!(
			text.contains("- release-checklist — What to run before a release.\n"),
			"{text}"
		);
		assert!(text.contains("- data-analysis — "));
		assert!(!text.contains("Loaded skill"));
		assert!(!rebuild_requested());

		let listed = exec_with(
			SkillArgs {
				action: None,
				name: None,
				path: None,
			},
			&workspace.0,
		)
		.unwrap();
		assert!(
			listed.starts_with(&format!("skill: {} installed\n", BUILTINS.len() + 1)),
			"{listed}"
		);
		assert!(listed.contains("- release-checklist [workspace] — "));

		let loaded = exec_with(
			SkillArgs {
				action: Some("load".to_string()),
				name: Some(" release-checklist ".to_string()),
				path: None,
			},
			&workspace.0,
		)
		.unwrap();
		assert!(loaded.contains("# Skill: release-checklist\n"), "{loaded}");
		assert!(loaded.contains("Run the gate.\n"));
		assert!(rebuild_requested());
		assert_eq!(loaded_names(), ["release-checklist"]);

		let text = section(&workspace.0);
		assert!(text.contains("- release-checklist (loaded) — "), "{text}");
		assert!(
			text.contains("## Loaded skill: release-checklist\n# Release\n"),
			"{text}"
		);
		assert!(take_rebuild_request());
		assert!(!rebuild_requested());

		let read = exec_with(
			SkillArgs {
				action: Some("read".to_string()),
				name: Some("release-checklist".to_string()),
				path: Some("SKILL.md".to_string()),
			},
			&workspace.0,
		)
		.unwrap();
		assert!(read.ends_with("Run the gate.\n"), "{read}");

		let missing = exec_with(
			SkillArgs {
				action: Some("load".to_string()),
				name: Some("nope".to_string()),
				path: None,
			},
			&workspace.0,
		)
		.unwrap_err()
		.to_string();
		assert!(
			missing.starts_with("unknown skill `nope`; installed: "),
			"{missing}"
		);
		assert!(
			exec_with(
				SkillArgs {
					action: Some("fly".to_string()),
					name: None,
					path: None
				},
				&workspace.0
			)
			.is_err()
		);
		assert!(
			exec_with(
				SkillArgs {
					action: Some("load".to_string()),
					name: None,
					path: None
				},
				&workspace.0
			)
			.is_err()
		);

		// A skill removed from the disk is not carried any more.
		std::fs::remove_dir_all(workspace.0.join(".refinery/skills/release-checklist"))
			.unwrap();
		let text = section(&Temp::new("loaded-elsewhere").0);
		assert!(!text.contains("Loaded skill"), "{text}");
		assert!(loaded_names().is_empty());
		reset_for_tests();
	}

	#[test]
	fn a_task_can_name_skills_for_a_subagent() {
		let workspace = Temp::new("bodies");
		workspace.write(".refinery/skills/release-checklist/SKILL.md", RELEASE);
		let bodies = bodies_of(
			&workspace.0,
			&["release-checklist".to_string(), "data-analysis".to_string()],
		)
		.unwrap();
		assert!(
			bodies.starts_with("\n\n# Skill: release-checklist\n# Release\n"),
			"{bodies}"
		);
		assert!(bodies.contains("# Skill: data-analysis\n"));
		let error = bodies_of(&workspace.0, &["nope".to_string()]).unwrap_err();
		assert!(error.contains("unknown skill `nope`"));
		assert_eq!(bodies_of(&workspace.0, &[]).unwrap(), "");
	}
}
