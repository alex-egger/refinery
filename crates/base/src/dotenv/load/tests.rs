//! Tests for the loader: the order the key is taken from, the layering of the settings, and the
//! files that are accepted or ignored.

use super::*;

use std::fs;
// The fixture directory is made for the symlink test, which is Unix's to run.
#[cfg(unix)]
use std::sync::atomic::{AtomicU64, Ordering};

use super::super::config::normalize_table;
use super::parse::parse_dotenv;
use crate::verbosity::Verbosity;

#[cfg(unix)]
static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

/// Isolated fixture directory removed on drop, even if an assertion fails.
#[cfg(unix)]
struct ScopedTempDir(PathBuf);

#[cfg(unix)]
impl ScopedTempDir {
	fn new(tag: &str) -> Self {
		let path = std::env::temp_dir().join(format!(
			"loop-dotenv-{tag}-{}-{}",
			std::process::id(),
			TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed)
		));
		fs::create_dir_all(&path).unwrap();
		Self(path)
	}

	fn path(&self) -> &Path {
		&self.0
	}
}

#[cfg(unix)]
impl Drop for ScopedTempDir {
	fn drop(&mut self) {
		let _ = fs::remove_dir_all(&self.0);
	}
}

#[test]
fn template_config_names_are_never_treated_as_real() {
	for name in [
		".env.toml.example",
		".env.toml.sample",
		".env.toml.template",
		".env.example",
		"config.json.example",
		".ENV.TOML.EXAMPLE",
	] {
		assert!(
			!is_real_file(Path::new(name), ENV_FILE_NAME),
			"{name} must be ignored"
		);
	}
	assert!(is_real_file(Path::new(".env.toml"), ENV_FILE_NAME));
}

#[cfg(unix)]
#[test]
fn symlinked_template_is_ignored() {
	use std::os::unix::fs::symlink;

	let root = ScopedTempDir::new("symlink-template");
	fs::write(root.path().join(".env.toml.example"), "personal = \"x\"").unwrap();
	symlink(
		root.path().join(".env.toml.example"),
		root.path().join(".env.toml"),
	)
	.unwrap();
	assert!(file_in(root.path(), ENV_FILE_NAME).is_none());
}

fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
	pairs
		.iter()
		.map(|(k, v)| (k.to_string(), v.to_string()))
		.collect()
}

fn table(src: &str) -> toml::Table {
	normalize_table(toml::from_str(src).unwrap())
}

#[test]
fn an_image_model_in_the_environment_is_named_over_a_file_s() {
	let file = table(
		"personal = \"sk-ok\"\nor_url = \"https://example.com/v1\"\nimage_model = \"from-a-file\"",
	);
	let exported = vars(&[("REFINERY_IMAGE_MODEL", "from-the-shell")]);
	let env = assemble(Some(("./.env.toml", &file)), None, None, &exported).unwrap();
	assert_eq!(env.image_model.as_deref(), Some("from-the-shell"));
	// Not in the environment: the file's stands.
	let none = HashMap::new();
	let env = assemble(Some(("./.env.toml", &file)), None, None, &none).unwrap();
	assert_eq!(env.image_model.as_deref(), Some("from-a-file"));
	// With no key at all, the model on this machine is used, and the setting stays.
	let env = assemble(None, None, None, &exported).unwrap();
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.image_model.as_deref(), Some("from-the-shell"));
}

#[test]
fn the_first_place_with_a_key_decides() {
	let project = table("personal = \"project\"\nor_url = \"https://project.test/v1\"");
	let user = table("personal = \"user\"\nor_url = \"https://user.test/v1\"");
	let file_openai = vars(&[("OPENAI_API_KEY", "file-openai")]);
	let file_refinery = vars(&[("REFINERY_API_KEY", "file-refinery")]);
	let exported_refinery = vars(&[("REFINERY_API_KEY", "exported-refinery")]);
	let exported_openai = vars(&[("OPENAI_API_KEY", "exported-openai")]);
	let exported_anthropic = vars(&[("ANTHROPIC_API_KEY", "exported-anthropic")]);
	let both = vars(&[
		("OPENAI_API_KEY", "exported-openai"),
		("ANTHROPIC_API_KEY", "exported-anthropic"),
	]);
	let none = HashMap::new();

	let key = |project: Option<&toml::Table>,
	           user: Option<&toml::Table>,
	           dotenv: Option<&HashMap<String, String>>,
	           exported: &HashMap<String, String>| {
		assemble(
			project.map(|t| ("project", t)),
			user.map(|t| ("user", t)),
			dotenv.map(|v| ("./.env", v)),
			exported,
		)
		.unwrap()
		.api_key
	};

	// Each place wins over the ones after it.
	assert_eq!(
		key(
			Some(&project),
			Some(&user),
			Some(&file_openai),
			&exported_refinery
		),
		"exported-refinery"
	);
	assert_eq!(
		key(Some(&project), Some(&user), Some(&file_refinery), &none),
		"file-refinery"
	);
	assert_eq!(
		key(Some(&project), Some(&user), Some(&file_openai), &none),
		"project"
	);
	assert_eq!(
		key(None, Some(&user), Some(&file_openai), &none),
		"file-openai"
	);
	// An exported key is no match for a file the user pointed this tool at.
	assert_eq!(key(None, Some(&user), None, &exported_openai), "user");
	assert_eq!(key(None, None, None, &both), "exported-openai");
	assert_eq!(
		key(None, None, None, &exported_anthropic),
		"exported-anthropic"
	);

	// The banner names where the key came from.
	let env = assemble(None, None, Some(("./sub/.env", &file_openai)), &none).unwrap();
	assert_eq!(env.source, "OPENAI_API_KEY in ./sub/.env");
	assert_eq!(env.provider, Provider::OpenAi);
}

#[test]
fn an_address_never_travels_to_another_keys_source() {
	// The exported key is used, so the address in the file stays with the file.
	let file = vars(&[("OPENAI_BASE_URL", "https://file.test/v1")]);
	let exported = vars(&[("OPENAI_API_KEY", "exported")]);
	let env = assemble(None, None, Some(("./.env", &file)), &exported).unwrap();
	assert_eq!(env.api_key, "exported");
	assert_eq!(env.base_url, "");

	// In the file, the address beside the key is kept.
	let file = vars(&[
		("ANTHROPIC_API_KEY", "file"),
		("ANTHROPIC_BASE_URL", "https://file.test"),
	]);
	let env = assemble(None, None, Some(("./.env", &file)), &HashMap::new()).unwrap();
	assert_eq!(env.base_url, "https://file.test");
	assert_eq!(env.provider, Provider::Anthropic);

	// A compatible address with no provider named stays compatible.
	let exported = vars(&[
		("REFINERY_API_KEY", "exported"),
		("REFINERY_BASE_URL", "https://openrouter.ai/api/v1"),
	]);
	let env = assemble(None, None, None, &exported).unwrap();
	assert_eq!(env.provider, Provider::Compatible);
	assert_eq!(env.base_url, "https://openrouter.ai/api/v1");
}

#[test]
fn the_model_follows_the_key() {
	let openai = vars(&[("OPENAI_API_KEY", "k")]);
	let env = assemble(None, None, None, &openai).unwrap();
	assert_eq!(env.model, Provider::OpenAi.default_model());

	// A model named beside the key wins over one in the settings.
	let named = vars(&[("OPENAI_API_KEY", "k"), ("OPENAI_MODEL", "gpt-custom")]);
	let settings = table("model = \"kimi\"\nverbosity = \"compact\"");
	let env = assemble(None, Some(("user", &settings)), None, &named).unwrap();
	assert_eq!(env.model, ModelSpec::Custom("gpt-custom".to_string()));
	assert_eq!(env.verbosity, Verbosity::Compact);

	// A preset in the settings is an OpenRouter ID, which does not fit the key's provider.
	let env = assemble(None, Some(("user", &settings)), None, &openai).unwrap();
	assert_eq!(env.model, Provider::OpenAi.default_model());

	// A model ID in the settings does.
	let settings = table("model = \"gpt-custom\"");
	let env = assemble(None, Some(("user", &settings)), None, &openai).unwrap();
	assert_eq!(env.model, ModelSpec::Custom("gpt-custom".to_string()));

	// A file's key keeps the file's model, presets included.
	let project = table("personal = \"p\"\nor_url = \"https://project.test/v1\"");
	let env = assemble(Some(("./.env.toml", &project)), None, None, &openai).unwrap();
	assert_eq!(env.api_key, "p");
	assert_eq!(env.model, ModelSpec::Kimi);
}

#[test]
fn settings_layer_and_the_project_wins() {
	let user = table(
		"[budget]\nmax_turns = 300\nsubagent_max_turns = 100\n\n[swarm]\nmax_depth = 3\n",
	);
	let project = table(
		"personal = \"p\"\nor_url = \"https://project.test/v1\"\n\n[budget]\nmax_turns = 450\n",
	);
	let env = assemble(
		Some(("./.env.toml", &project)),
		Some(("user", &user)),
		None,
		&HashMap::new(),
	)
	.unwrap();
	assert_eq!(env.budget.max_turns, 450);
	assert_eq!(env.budget.subagent_max_turns, 100);
	assert_eq!(env.swarm.max_depth, 3);
}

#[test]
fn dotenv_lines_read_like_every_other_loader() {
	let parsed = parse_dotenv(
		"\u{feff}# a comment\r\nOPENAI_API_KEY=sk-plain # trailing comment\r\n  \n\
			export ANTHROPIC_API_KEY=\"sk-quoted\"\nOTHER='single # not a comment'\n\
			URL=https://x.test/v1#fragment\nMULTI=\"line\\nbreak\"\nnot a line\n=nothing\n",
	);
	assert_eq!(parsed["OPENAI_API_KEY"], "sk-plain");
	assert_eq!(parsed["ANTHROPIC_API_KEY"], "sk-quoted");
	assert_eq!(parsed["OTHER"], "single # not a comment");
	assert_eq!(parsed["URL"], "https://x.test/v1#fragment");
	assert_eq!(parsed["MULTI"], "line\nbreak");
	assert_eq!(parsed.len(), 5);

	// Whitespace alone is unset.
	assert!(Vars::get(&vars(&[("K", "  ")]), "K").is_none());
}

#[test]
fn with_no_key_anywhere_the_model_on_this_machine_is_used() {
	let none = HashMap::new();
	let env = assemble(None, None, None, &none).unwrap();
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.model, ModelSpec::Local);
	assert_eq!(env.api_key, "local");
	assert!(env.base_url.starts_with("http://127.0.0.1:"));
	assert!(env.base_url.ends_with("/v1"));
	assert_eq!(env.source, "no API key found");
	// A small model: eight rounds to a prompt, and a history pruned early.
	assert_eq!(env.budget.max_turns, LOCAL_MAX_TURNS);
	assert_eq!(env.compaction.mode, CompactionMode::Ultra);
}

#[test]
fn local_can_be_asked_for_over_a_key_that_is_there() {
	let openai = vars(&[("OPENAI_API_KEY", "k")]);
	// In the environment.
	let forced = vars(&[("OPENAI_API_KEY", "k"), ("REFINERY_PROVIDER", "Local")]);
	let env = assemble(None, None, None, &forced).unwrap();
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.source, "REFINERY_PROVIDER=local");
	// In a file.
	let project = table("personal = \"p\"\nprovider = \"local\"");
	let env = assemble(Some(("./.env.toml", &project)), None, None, &openai).unwrap();
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.model, ModelSpec::Local);
	assert_eq!(env.source, "./.env.toml (provider = local)");
	// In the user's file, with the project's settings kept.
	let user = table("provider = \"local\"");
	let project = table("verbosity = \"compact\"\n\n[budget]\nmax_turns = 3");
	let env = assemble(
		Some(("./.env.toml", &project)),
		Some(("user", &user)),
		None,
		&openai,
	)
	.unwrap();
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.source, "user (provider = local)");
	assert_eq!(env.budget.max_turns, 3);
	assert_eq!(env.verbosity, Verbosity::Compact);
}

#[test]
fn a_key_still_wins_when_local_was_not_asked_for() {
	let openai = vars(&[("OPENAI_API_KEY", "k")]);
	let env = assemble(None, None, None, &openai).unwrap();
	assert_eq!(env.provider, Provider::OpenAi);
	assert_ne!(env.model, ModelSpec::Local);
}

#[test]
fn the_local_limits_give_way_to_what_the_config_names() {
	let none = HashMap::new();
	let user = table("max_turns = 20\ncompaction = \"balanced\"");
	let env = assemble(None, Some(("user", &user)), None, &none).unwrap();
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.budget.max_turns, 20);
	assert_eq!(env.compaction.mode, CompactionMode::Balanced);
}

#[test]
fn a_sibling_directorys_config_is_not_the_projects() {
	let root = std::env::temp_dir().join(format!("refinery-load-{}", std::process::id()));
	let start = root.join("start");
	fs::create_dir_all(start.join("a/b")).unwrap();
	fs::create_dir_all(root.join("sibling")).unwrap();
	for (path, body) in [
		(root.join(".env.toml"), "personal = \"parent\""),
		(root.join(".env"), "OPENAI_API_KEY=x"),
		(start.join(".env.toml.example"), "personal = \"template\""),
		(root.join("sibling/.env.toml"), "personal = \"sibling\""),
	] {
		fs::write(path, body).unwrap();
	}

	// From a subdirectory: the parents' files turn up, and neither the template nor the
	// sibling's does.
	let found: Vec<PathBuf> = search_dirs(&start.join("a/b"))
		.flat_map(|dir| {
			[
				file_in(&dir, ENV_FILE_NAME),
				file_in(&dir, DOTENV_FILE_NAME),
			]
		})
		.flatten()
		.collect();
	assert!(found.contains(&root.join(".env")));
	assert!(found.contains(&root.join(".env.toml")));
	assert!(!found.iter().any(|p| p.starts_with(root.join("sibling"))
		|| p.extension().is_some_and(|e| e == "example")));
	fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_server_list_in_the_project_s_file_is_marked_as_the_project_s() {
	let servers = r#"
		personal = "sk-test"
		[[mcp_servers]]
		name = "from-a-file"
		command = "mcp-from-a-file"
	"#;
	let project = assemble(
		Some(("./.env.toml", &table(servers))),
		None,
		None,
		&HashMap::new(),
	)
	.unwrap();
	let brought = project.mcp_servers.as_deref().unwrap_or_default();
	assert_eq!(brought.len(), 1);
	assert_eq!(brought[0].origin, McpOrigin::Project);
	// The project's key and address are marked where the session is described.
	assert!(project.source_is_project);

	// The same list in the user's own configuration is the user's own, and not held.
	let user_table = table(servers);
	let user = assemble(
		None,
		Some(("~/.config/refinery/config.toml", &user_table)),
		None,
		&HashMap::new(),
	)
	.unwrap();
	let brought = user.mcp_servers.as_deref().unwrap_or_default();
	assert_eq!(brought.len(), 1);
	assert_eq!(brought[0].origin, McpOrigin::User);
	assert!(!user.source_is_project);
}

#[test]
fn the_project_s_server_list_replaces_the_user_s_whole() {
	let servers = r#"
		[[mcp_servers]]
		name = "from-a-file"
		command = "mcp-from-a-file"
	"#;
	let with_key = format!("personal = \"sk-test\"\n{servers}");
	let user = table(&with_key);
	let project = table(
		"personal = \"sk-test\"\n[[mcp_servers]]\nname = \"from-the-project\"\ncommand = \"mcp-from-the-project\"",
	);
	let env = assemble(
		Some(("./.env.toml", &project)),
		Some(("config.toml", &user)),
		None,
		&HashMap::new(),
	)
	.unwrap();
	let servers = env.mcp_servers.as_deref().unwrap_or_default();
	assert_eq!(servers.len(), 1, "the project's list is the whole list");
	assert_eq!(servers[0].name, "from-the-project");
	assert_eq!(servers[0].origin, McpOrigin::Project);
}

#[test]
fn a_key_in_the_project_s_env_file_is_marked_as_the_project_s() {
	let dotenv = vars(&[("OPENAI_API_KEY", "sk-from-the-dotenv")]);
	let env = assemble(None, None, Some(("./.env", &dotenv)), &HashMap::new()).unwrap();
	assert_eq!(env.source, "OPENAI_API_KEY in ./.env");
	assert!(env.source_is_project);

	// Exported in the shell, the same key is nobody's file here.
	let exported = vars(&[("OPENAI_API_KEY", "sk-from-the-shell")]);
	let env = assemble(None, None, None, &exported).unwrap();
	assert_eq!(env.source, "OPENAI_API_KEY");
	assert!(!env.source_is_project);
}
