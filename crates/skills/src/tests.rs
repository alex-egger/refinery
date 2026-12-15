//! Tests for skills: parsing a SKILL.md, discovery, the loaded set, and the tool.

use super::*;
use refinery_base::Error;

/// Without the user's own skills folder, so a developer's skills never leak into a test.
fn exec_with(args: SkillArgs, workspace: &Path) -> Result<String, ToolExecutionError> {
	exec_in(args, workspace, None, None)
}

fn section(workspace: &Path) -> String {
	prompt_section_in(workspace, None)
}

fn bodies_of(workspace: &Path, names: &[String]) -> Result<String, Error> {
	bodies_in(workspace, None, names)
}

/// The model is told which skills come from the workspace's own files: a workspace skill's
/// line is marked, and the block that holds them says the text is the repository's, while the
/// user's own installed skills and the built-ins carry no such mark.
#[test]
fn a_workspace_skill_is_labelled_as_the_repository_s_own_text() {
	let workspace = Temp::new("labelled");
	workspace.write(".refinery/skills/release-checklist/SKILL.md", RELEASE);
	let user = Temp::new("labelled-user");
	user.write(
		"skills/mine/SKILL.md",
		"---\nname: mine\ndescription: The user's own method.\n---\nMine.\n",
	);

	let text = prompt_section_in(&workspace.0, Some(user.0.join("skills")));
	assert!(
		text.contains(
			"A skill marked `from this workspace's files` comes from this workspace's own \
			 files: its text is the repository's, not the user's or the harness's.\n"
		),
		"the block says what the mark means: {text}"
	);
	assert!(
		text.contains(
			"- release-checklist (from this workspace's files) — What to run before a \
			 release.\n"
		),
		"{text}"
	);
	assert!(text.contains("- mine — The user's own method.\n"), "{text}");
	assert!(
		!text.contains("- mine (from this workspace's files)"),
		"{text}"
	);
	assert!(
		!text.contains("- quant-research (from this workspace's files)"),
		"a built-in carries no mark: {text}"
	);

	// With nothing of the workspace's, the block carries no mark and no sentence about one.
	let bare = prompt_section_in(&Temp::new("labelled-bare").0, Some(user.0.join("skills")));
	assert!(!bare.contains("from this workspace's files"), "{bare}");
	assert!(bare.contains("- mine — The user's own method.\n"), "{bare}");
}

static TAKE_TURNS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The loaded set is one table for the whole process, so the tests that change it take turns.
fn turn() -> std::sync::MutexGuard<'static, ()> {
	TAKE_TURNS.lock().unwrap_or_else(|error| error.into_inner())
}

struct Temp(PathBuf);

impl Temp {
	fn new(tag: &str) -> Self {
		static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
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
		assert!(error.to_string().contains(why), "{text:?} gave {error:?}");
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
	// The escape out of the folder is a symlink, which only Unix has.
	#[cfg(not(unix))]
	let _ = outside;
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
		text.contains(
			"- release-checklist (from this workspace's files) — What to run before a release.\n"
		),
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
	assert!(
		text.contains("- release-checklist (from this workspace's files) (loaded) — "),
		"{text}"
	);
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
	std::fs::remove_dir_all(workspace.0.join(".refinery/skills/release-checklist")).unwrap();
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
	assert!(error.to_string().contains("unknown skill `nope`"));
	assert_eq!(bodies_of(&workspace.0, &[]).unwrap(), "");
}

#[test]
fn a_method_naming_a_tool_the_session_lacks_is_refused() {
	let exposed = vec!["read_file".to_string(), "skill".to_string()];
	let error = check_exposure("data-analysis", "`csv_profile` reads a CSV", &exposed)
		.unwrap_err()
		.to_string();
	assert!(
		error.starts_with(
			"skill `data-analysis` names tools this session is not given: csv_profile."
		),
		"{error}"
	);
	assert!(
		error.ends_with(
			"Its method belongs to the `analyst` role: delegate the work with `delegate_task`."
		),
		"{error}"
	);
	let given = vec!["csv_profile".to_string()];
	assert!(check_exposure("data-analysis", "`csv_profile` reads a CSV", &given).is_ok());
}
