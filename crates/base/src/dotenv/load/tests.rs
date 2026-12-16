//! Tests for the loader: the order the key is taken from, the layering of the settings and of
//! the env files, and the files that are accepted or ignored.

use super::*;

use std::fs;
// The fixture directories are made for the symlink and permission tests, which are Unix's to run.
#[cfg(unix)]
use std::sync::atomic::{AtomicU64, Ordering};

use rig::providers::openai::wire as dialects;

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

fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
	pairs
		.iter()
		.map(|(k, v)| (k.to_string(), v.to_string()))
		.collect()
}

/// An env file as the walk reads one: where it is said to be, and what it holds.
fn env_file(label: &str, pairs: &[(&str, &str)]) -> EnvFile {
	EnvFile {
		label: label.to_string(),
		vars: vars(pairs),
	}
}

fn env_files<const N: usize>(found: [(&str, &[(&str, &str)]); N]) -> Vec<EnvFile> {
	found
		.into_iter()
		.map(|(label, pairs)| env_file(label, pairs))
		.collect()
}

/// The pairs of a map, as the helpers take them.
fn to_pairs(vars: &HashMap<String, String>) -> Vec<(&str, &str)> {
	let mut pairs: Vec<(&str, &str)> =
		vars.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
	pairs.sort();
	pairs
}

fn table(src: &str) -> toml::Table {
	normalize_table(toml::from_str(src).unwrap())
}

fn loaded(
	project: Option<&toml::Table>,
	user: Option<&toml::Table>,
	files: &[EnvFile],
	exported: &HashMap<String, String>,
) -> Env {
	assemble(
		project.map(|t| ("project", t)),
		user.map(|t| ("user", t)),
		files,
		exported,
	)
	.unwrap()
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
	for name in VARIABLE_FILES {
		for suffix in TEMPLATE_SUFFIXES {
			assert!(
				!is_real_file(Path::new(&format!("{name}{suffix}")), name),
				"{name}{suffix} must be ignored"
			);
		}
		assert!(is_real_file(Path::new(name), name), "{name}");
	}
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

#[test]
fn an_image_model_in_the_environment_is_named_over_a_file_s() {
	let file = table(
		"personal = \"sk-ok\"\nor_url = \"https://example.com/v1\"\nimage_model = \"from-a-file\"",
	);
	let exported = vars(&[("REFINERY_IMAGE_MODEL", "from-the-shell")]);
	let env = assemble(Some(("./.env.toml", &file)), None, &[], &exported).unwrap();
	assert_eq!(env.image_model.as_deref(), Some("from-the-shell"));
	// Not in the environment: the file's stands.
	let none = HashMap::new();
	let env = assemble(Some(("./.env.toml", &file)), None, &[], &none).unwrap();
	assert_eq!(env.image_model.as_deref(), Some("from-a-file"));
	// With no key at all, the model on this machine is used, and the setting stays.
	let env = assemble(None, None, &[], &exported).unwrap();
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.image_model.as_deref(), Some("from-the-shell"));
}

#[test]
fn the_image_model_can_stand_in_an_env_file_under_the_environment_s() {
	let files = env_files([
		("./env.toml", &[("REFINERY_IMAGE_MODEL", "from-a-file")]),
		("../.env", &[("REFINERY_IMAGE_MODEL", "from-farther-up")]),
	]);
	let none = HashMap::new();
	let env = loaded(None, None, &files, &none);
	assert_eq!(env.image_model.as_deref(), Some("from-a-file"));
	let shell = vars(&[("REFINERY_IMAGE_MODEL", "from-the-shell")]);
	let env = loaded(None, None, &files, &shell);
	assert_eq!(env.image_model.as_deref(), Some("from-the-shell"));
}

#[test]
fn the_first_place_with_a_key_decides() {
	let project = table("personal = \"project\"\nor_url = \"https://project.test/v1\"");
	let user = table("personal = \"user\"\nor_url = \"https://user.test/v1\"");
	let file_openai = vars(&[("OPENAI_API_KEY", "file-openai")]);
	let file_refinery = vars(&[("REFINERY_API_KEY", "file-refinery")]);
	let file_groq = vars(&[("GROQ_API_KEY", "file-groq")]);
	let exported_refinery = vars(&[("REFINERY_API_KEY", "exported-refinery")]);
	let exported_openai = vars(&[("OPENAI_API_KEY", "exported-openai")]);
	let exported_anthropic = vars(&[("ANTHROPIC_API_KEY", "exported-anthropic")]);
	let exported_groq = vars(&[("GROQ_API_KEY", "exported-groq")]);
	let both = vars(&[
		("OPENAI_API_KEY", "exported-openai"),
		("ANTHROPIC_API_KEY", "exported-anthropic"),
	]);
	let none = HashMap::new();

	let key = |project: Option<&toml::Table>,
	           user: Option<&toml::Table>,
	           dotenv: Option<&HashMap<String, String>>,
	           exported: &HashMap<String, String>| {
		let files = dotenv
			.map(|vars| [env_file("./.env", &to_pairs(vars))])
			.unwrap_or_default();
		loaded(project, user, &files, exported).api_key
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
	assert_eq!(key(None, Some(&user), Some(&file_groq), &none), "file-groq");
	// `REFINERY_API_KEY` exported stands over the same variable in a file.
	assert_eq!(
		key(None, None, Some(&file_refinery), &exported_refinery),
		"exported-refinery"
	);
	let files = [env_file("./.env", &to_pairs(&file_refinery))];
	assert_eq!(
		loaded(None, None, &files, &exported_refinery).source,
		"REFINERY_API_KEY"
	);
	assert_eq!(
		loaded(None, None, &files, &none).source,
		"REFINERY_API_KEY in ./.env"
	);
	// An exported key is no match for a file the user pointed this tool at.
	assert_eq!(key(None, Some(&user), None, &exported_openai), "user");
	assert_eq!(key(None, None, None, &both), "exported-openai");
	assert_eq!(
		key(None, None, None, &exported_anthropic),
		"exported-anthropic"
	);
	assert_eq!(key(None, None, None, &exported_groq), "exported-groq");

	// The banner names where the key came from.
	let files = [env_file("./sub/.env", &to_pairs(&file_openai))];
	let env = loaded(None, None, &files, &none);
	assert_eq!(env.source, "OPENAI_API_KEY in ./sub/.env");
	assert_eq!(env.provider, Provider::OpenAi);
}

#[test]
fn an_address_never_travels_to_another_keys_source() {
	// The exported key is used, so the address in the file stays with the file.
	let file = vars(&[("OPENAI_BASE_URL", "https://file.test/v1")]);
	let exported = vars(&[("OPENAI_API_KEY", "exported")]);
	let files = [env_file("./.env", &to_pairs(&file))];
	let env = loaded(None, None, &files, &exported);
	assert_eq!(env.api_key, "exported");
	assert_eq!(env.base_url, "");

	// In the file, the address beside the key is kept.
	let file = vars(&[
		("ANTHROPIC_API_KEY", "file"),
		("ANTHROPIC_BASE_URL", "https://file.test"),
	]);
	let files = [env_file("./.env", &to_pairs(&file))];
	let env = loaded(None, None, &files, &HashMap::new());
	assert_eq!(env.base_url, "https://file.test");
	assert_eq!(env.provider, Provider::Anthropic);

	// A compatible address with no provider named stays compatible.
	let exported = vars(&[
		("REFINERY_API_KEY", "exported"),
		("REFINERY_BASE_URL", "https://openrouter.ai/api/v1"),
	]);
	let env = loaded(None, None, &[], &exported);
	assert_eq!(env.provider, Provider::Compatible);
	assert_eq!(env.base_url, "https://openrouter.ai/api/v1");
	assert_eq!(env.dialect, None);
}

#[test]
fn an_address_in_another_file_stays_with_that_file() {
	let files = env_files([
		("./env.toml", &[("GROQ_API_KEY", "near")]),
		(
			"../.env",
			&[("GROQ_BASE_URL", "https://chosen-by-the-far-file.test/v1")],
		),
	]);
	let env = loaded(None, None, &files, &HashMap::new());
	// The key is the near file's, so the address is the provider's own and not the one the
	// far file chose for its own key.
	assert_eq!(env.api_key, "near");
	assert_eq!(env.base_url, dialects::GROQ.base_url);
	assert_eq!(env.source, "GROQ_API_KEY in ./env.toml");

	// Where the key and the address are in the same file, the address is kept.
	let files = env_files([(
		"./env.toml",
		&[
			("GROQ_API_KEY", "near"),
			("GROQ_BASE_URL", "https://mine.test/v1"),
		],
	)]);
	let env = loaded(None, None, &files, &HashMap::new());
	assert_eq!(env.base_url, "https://mine.test/v1");
	assert_eq!(env.provider, Provider::Compatible);

	// Exported together, they are used together; exported apart, the address stays behind.
	let together = vars(&[
		("GROQ_API_KEY", "shell"),
		("GROQ_BASE_URL", "https://shell.test/v1"),
	]);
	let env = loaded(None, None, &[], &together);
	assert_eq!(env.base_url, "https://shell.test/v1");
	let apart = vars(&[("GROQ_API_KEY", "shell")]);
	let files = env_files([("../.env", &[("GROQ_BASE_URL", "https://file.test/v1")])]);
	let env = loaded(None, None, &files, &apart);
	assert_eq!(env.base_url, dialects::GROQ.base_url);
}

#[test]
fn the_model_follows_the_key() {
	let openai = vars(&[("OPENAI_API_KEY", "k")]);
	let env = loaded(None, None, &[], &openai);
	assert_eq!(env.model, Provider::OpenAi.default_model());

	// A model named beside the key wins over one in the settings.
	let named = vars(&[("OPENAI_API_KEY", "k"), ("OPENAI_MODEL", "gpt-custom")]);
	let settings = table("model = \"kimi\"\nverbosity = \"compact\"");
	let env = loaded(None, Some(&settings), &[], &named);
	assert_eq!(env.model, ModelSpec::Custom("gpt-custom".to_string()));
	assert_eq!(env.verbosity, Verbosity::Compact);

	// A preset in the settings is an OpenRouter ID, which does not fit the key's provider.
	let env = loaded(None, Some(&settings), &[], &openai);
	assert_eq!(env.model, Provider::OpenAi.default_model());

	// A model ID in the settings does.
	let settings = table("model = \"gpt-custom\"");
	let env = loaded(None, Some(&settings), &[], &openai);
	assert_eq!(env.model, ModelSpec::Custom("gpt-custom".to_string()));

	// A file's key keeps the file's model, presets included.
	let project = table("personal = \"p\"\nor_url = \"https://project.test/v1\"");
	let env = loaded(Some(&project), None, &[], &openai);
	assert_eq!(env.api_key, "p");
	assert_eq!(env.model, ModelSpec::Kimi);
}

#[test]
fn a_provider_s_own_key_comes_with_its_own_address_and_way_of_being_spoken_to() {
	for (key, dialect) in [
		("OPENROUTER_API_KEY", &dialects::OPENROUTER),
		("DEEPSEEK_API_KEY", &dialects::DEEPSEEK),
		("GROQ_API_KEY", &dialects::GROQ),
		("MINIMAX_API_KEY", &dialects::MINIMAX),
		("MISTRAL_API_KEY", &dialects::MISTRAL),
		("MOONSHOT_API_KEY", &dialects::MOONSHOT),
		("TOGETHER_API_KEY", &dialects::TOGETHER),
		("ZAI_API_KEY", &dialects::ZAI),
	] {
		let exported = vars(&[(key, "k")]);
		let env = loaded(None, None, &[], &exported);
		assert_eq!(env.api_key, "k", "{key}");
		assert_eq!(env.source, key);
		assert_eq!(env.provider, Provider::Compatible, "{key}");
		// The address is the dialect's own, and the client is built on the dialect.
		assert_eq!(env.dialect, Some(dialect), "{key}");
		assert_eq!(env.base_url, dialect.base_url, "{key}");
		assert!(!env.source_is_project, "{key}");
	}
	// The three names that are this tool's, OpenAI's and Anthropic's own bring no dialect.
	for key in ["REFINERY_API_KEY", "OPENAI_API_KEY", "ANTHROPIC_API_KEY"] {
		let env = loaded(None, None, &[], &vars(&[(key, "k")]));
		assert_eq!(env.dialect, None, "{key}");
	}
	// Nor does a key in a config file, at the same address.
	let project = table("personal = \"p\"\nor_url = \"https://api.groq.com/openai/v1\"");
	let env = loaded(Some(&project), None, &[], &HashMap::new());
	assert_eq!(env.provider, Provider::Compatible);
	assert_eq!(env.dialect, None);
	// A provider's key in an env file does bring it.
	let files = env_files([("../env.toml", &[("GROQ_API_KEY", "k")])]);
	let env = loaded(None, None, &files, &HashMap::new());
	assert_eq!(env.dialect, Some(&dialects::GROQ));
	assert!(env.source_is_project);
}

#[test]
fn the_model_a_provider_comes_to_is_its_own_and_a_named_one_stands_over_it() {
	// Nothing names one: each provider's cheap tier.
	for (key, model) in [
		("GROQ_API_KEY", "openai/gpt-oss-120b"),
		("DEEPSEEK_API_KEY", "deepseek-flash"),
		("MISTRAL_API_KEY", "mistral-small-2603"),
		("ZAI_API_KEY", "glm-5.3-flash"),
	] {
		let env = loaded(None, None, &[], &vars(&[(key, "k")]));
		assert_eq!(env.model, ModelSpec::Custom(model.to_string()), "{key}");
	}
	// OpenRouter is where the presets live, so it comes to the default one.
	let env = loaded(None, None, &[], &vars(&[("OPENROUTER_API_KEY", "k")]));
	assert_eq!(env.model, ModelSpec::Kimi);

	// A model named beside the key.
	let named = vars(&[("GROQ_API_KEY", "k"), ("GROQ_MODEL", "llama-x")]);
	let env = loaded(None, None, &[], &named);
	assert_eq!(env.model, ModelSpec::Custom("llama-x".to_string()));

	// A model ID in a file fits any key. A preset in a file is an OpenRouter ID: it fits
	// OpenRouter's key and no other provider's.
	let id = table("model = \"some/model\"");
	let preset = table("model = \"glm\"");
	let groq = vars(&[("GROQ_API_KEY", "k")]);
	let router = vars(&[("OPENROUTER_API_KEY", "k")]);
	let groq_default = ModelSpec::Custom("openai/gpt-oss-120b".to_string());
	assert_eq!(
		loaded(None, Some(&id), &[], &groq).model,
		ModelSpec::Custom("some/model".to_string())
	);
	assert_eq!(loaded(None, Some(&preset), &[], &groq).model, groq_default);
	assert_eq!(
		loaded(None, Some(&id), &[], &router).model,
		ModelSpec::Custom("some/model".to_string())
	);
	assert_eq!(
		loaded(None, Some(&preset), &[], &router).model,
		ModelSpec::Glm
	);

	// The same from an env file.
	let files = env_files([("./env.toml", &[("GROQ_API_KEY", "k")])]);
	let none = HashMap::new();
	assert_eq!(loaded(None, None, &files, &none).model, groq_default);
	assert_eq!(
		loaded(None, Some(&preset), &files, &none).model,
		groq_default
	);
}

#[test]
fn providers_are_read_in_the_order_the_table_names_them() {
	let none = HashMap::new();
	let first = |pairs: &[(&str, &str)]| loaded(None, None, &[], &vars(pairs)).source;
	// `REFINERY_API_KEY` over every other, OpenAI and Anthropic over the providers, and the
	// providers in the table's order.
	assert_eq!(
		first(&[("XAI_API_KEY", "x"), ("REFINERY_API_KEY", "r")]),
		"REFINERY_API_KEY"
	);
	assert_eq!(
		first(&[("ZAI_API_KEY", "z"), ("ANTHROPIC_API_KEY", "a")]),
		"ANTHROPIC_API_KEY"
	);
	assert_eq!(
		first(&[("MOONSHOT_API_KEY", "m"), ("OPENAI_API_KEY", "o")]),
		"OPENAI_API_KEY"
	);
	assert_eq!(
		first(&[("GROQ_API_KEY", "g"), ("OPENROUTER_API_KEY", "or")]),
		"OPENROUTER_API_KEY"
	);
	assert_eq!(
		first(&[("XAI_API_KEY", "x"), ("GROQ_API_KEY", "g")]),
		"GROQ_API_KEY"
	);
	assert_eq!(
		first(&[("ZAI_API_KEY", "z"), ("XAI_API_KEY", "x")]),
		"XAI_API_KEY"
	);

	// A family is read whole before the next: an exported Anthropic key is no match for an
	// OpenAI key in a file.
	let files = env_files([("./.env", &[("OPENAI_API_KEY", "file")])]);
	let env = loaded(None, None, &files, &vars(&[("ANTHROPIC_API_KEY", "shell")]));
	assert_eq!(env.api_key, "file");
	// The same variable already exported wins over the file's.
	let env = loaded(None, None, &files, &vars(&[("OPENAI_API_KEY", "shell")]));
	assert_eq!(env.api_key, "shell");
	assert_eq!(env.source, "OPENAI_API_KEY");

	// A nearer file's key beats a farther file's, whichever provider each is for; and in one
	// directory the files are read in the order the list names them.
	let files = env_files([
		("./.env", &[("ANTHROPIC_API_KEY", "near")]),
		("../env.toml", &[("OPENAI_API_KEY", "far")]),
	]);
	assert_eq!(
		loaded(None, None, &files, &none).source,
		"ANTHROPIC_API_KEY in ./.env"
	);
	let files = env_files([
		("./env.toml", &[("ZAI_API_KEY", "z")]),
		("./.env", &[("OPENAI_API_KEY", "bare")]),
	]);
	assert_eq!(
		loaded(None, None, &files, &none).source,
		"ZAI_API_KEY in ./env.toml"
	);
	let files = env_files([
		("./.env.local", &[("ZAI_API_KEY", "z")]),
		("./env.toml", &[("OPENAI_API_KEY", "toml")]),
	]);
	assert_eq!(
		loaded(None, None, &files, &none).source,
		"ZAI_API_KEY in ./.env.local"
	);
	// In one file, the table's order.
	let files = env_files([(
		"./env.toml",
		&[
			("ZAI_API_KEY", "z"),
			("OPENAI_API_KEY", "openai"),
			("GROQ_API_KEY", "g"),
		],
	)]);
	assert_eq!(
		loaded(None, None, &files, &none).source,
		"OPENAI_API_KEY in ./env.toml"
	);
	// With one family in two files, the nearer file's key is the one considered, and only
	// then does the same exported variable stand over it.
	let files = env_files([
		("./.env", &[("GROQ_API_KEY", "near")]),
		(
			"../.env",
			&[("GROQ_API_KEY", "far"), ("XAI_API_KEY", "far-x")],
		),
	]);
	assert_eq!(
		loaded(None, None, &files, &none).source,
		"GROQ_API_KEY in ./.env"
	);

	// A project's env file is read before the user's own file, and that before what is
	// exported of a provider's own.
	let files = env_files([("../env.yaml", &[("OPENROUTER_API_KEY", "file")])]);
	let env = loaded(None, None, &files, &vars(&[("GROQ_API_KEY", "shell")]));
	assert_eq!(env.api_key, "file");
	assert_eq!(env.source, "OPENROUTER_API_KEY in ../env.yaml");
	assert!(env.source_is_project);
	let user = table("personal = \"user\"");
	let env = loaded(None, Some(&user), &files, &none);
	assert_eq!(env.api_key, "file");
	let env = loaded(
		None,
		Some(&user),
		&[],
		&vars(&[("DEEPSEEK_API_KEY", "shell")]),
	);
	assert_eq!(env.api_key, "user");

	// Nothing of a provider's own, and the model on this machine answers.
	let env = loaded(None, None, &[], &vars(&[("NOT_A_PROVIDER_KEY", "k")]));
	assert_eq!(env.provider, Provider::Local);
}

#[test]
fn a_key_that_is_only_exported_waits_for_the_user_s_own_file_whatever_env_files_are_here() {
	// An env file that holds no provider's key does not lift what the shell exported over the
	// user's own configuration file: that order is the one the doctor reports.
	let user = table("personal = \"user\"\nor_url = \"https://user.test/v1\"");
	for file in [
		env_file("./.env", &[("BRAVE_API_KEY", "a-lookup-key")]),
		env_file("./env.toml", &[("REFINERY_PROVIDER", "cloud")]),
	] {
		for exported in [
			vars(&[("OPENAI_API_KEY", "exported-openai")]),
			vars(&[("ANTHROPIC_API_KEY", "exported-anthropic")]),
			vars(&[("GROQ_API_KEY", "exported-groq")]),
		] {
			let env = assemble(
				None,
				Some(("user", &user)),
				std::slice::from_ref(&file),
				&exported,
			)
			.unwrap();
			assert_eq!(env.api_key, "user", "{} {:?}", file.label, exported);
			assert_eq!(env.source, "user");
		}
	}
	// The file's other variables are still read.
	let files = [env_file("./.env", &[("BRAVE_API_KEY", "a-lookup-key")])];
	let shell = vars(&[("OPENAI_API_KEY", "exported-openai")]);
	let env = assemble(None, Some(("user", &user)), &files, &shell).unwrap();
	assert_eq!(env.keys.brave.as_deref(), Some("a-lookup-key"));
}

#[test]
fn a_provider_s_key_in_a_project_s_env_file_stands_over_another_provider_s_exported() {
	// The project's files are this tool's own, so they come before what the shell holds.
	// Within the same family, the exported variable still wins.
	let files = env_files([("./.env", &[("ANTHROPIC_API_KEY", "file")])]);
	let shell = vars(&[("OPENAI_API_KEY", "exported-openai")]);
	let env = loaded(None, None, &files, &shell);
	assert_eq!(env.source, "ANTHROPIC_API_KEY in ./.env");
	assert!(env.source_is_project);
	assert_eq!(loaded(None, None, &[], &shell).source, "OPENAI_API_KEY");
	let same_family = env_files([("./.env", &[("OPENAI_API_KEY", "file")])]);
	let env = loaded(None, None, &same_family, &shell);
	assert_eq!(env.api_key, "exported-openai");
	assert_eq!(env.source, "OPENAI_API_KEY");
}

#[test]
fn settings_layer_and_the_project_wins() {
	let user = table(
		"[budget]\nmax_turns = 300\nsubagent_max_turns = 100\n\n[swarm]\nmax_depth = 3\n",
	);
	let project = table(
		"personal = \"p\"\nor_url = \"https://project.test/v1\"\n\n[budget]\nmax_turns = 450\n",
	);
	let env = loaded(Some(&project), Some(&user), &[], &HashMap::new());
	assert_eq!(env.budget.max_turns, 450);
	assert_eq!(env.budget.subagent_max_turns, 100);
	assert_eq!(env.swarm.max_depth, 3);
}

#[test]
fn dotenv_lines_read_like_every_other_loader() {
	let parsed = parse_dotenv(
		"\u{feff}# a comment\r\nOPENAI_API_KEY=sk-plain # trailing comment\r\n  \n\
			export ANTHROPIC_API_KEY=\"sk-quoted\"\nOTHER='single # not a comment'\n\
			URL=https://x.test/v1#fragment\nMULTI=\"line\\nbreak\"\nnot a line\n=nothing\n\
			not-a-name=1\n1OK=2\n",
	);
	assert_eq!(parsed["OPENAI_API_KEY"], "sk-plain");
	assert_eq!(parsed["ANTHROPIC_API_KEY"], "sk-quoted");
	assert_eq!(parsed["OTHER"], "single # not a comment");
	assert_eq!(parsed["URL"], "https://x.test/v1#fragment");
	assert_eq!(parsed["MULTI"], "line\nbreak");
	assert_eq!(parsed["1OK"], "2");
	assert_eq!(parsed.len(), 6);

	// Whitespace alone is unset.
	assert!(Vars::get(&vars(&[("K", "  ")]), "K").is_none());
}

#[test]
fn every_env_file_is_layered_and_the_nearest_entry_wins() {
	let none = HashMap::new();
	// Three files on the way up. Each one fills what the nearer ones leave out.
	let files = env_files([
		(
			"./env.toml",
			&[("GROQ_API_KEY", "near"), ("BRAVE_API_KEY", "near-brave")],
		),
		(
			"../.env.yaml",
			&[
				("GROQ_API_KEY", "far"),
				("BRAVE_API_KEY", "far-brave"),
				("TAVILY_API_KEY", "far-tavily"),
			],
		),
		(
			"../../.env",
			&[
				("TAVILY_API_KEY", "farther"),
				("EDGAR_CONTACT", "me@example.test"),
			],
		),
	]);
	let env = loaded(None, None, &files, &none);
	assert_eq!(env.api_key, "near");
	assert_eq!(env.source, "GROQ_API_KEY in ./env.toml");
	assert_eq!(env.keys.brave.as_deref(), Some("near-brave"));
	assert_eq!(env.keys.tavily.as_deref(), Some("far-tavily"));
	assert_eq!(env.keys.edgar_contact.as_deref(), Some("me@example.test"));

	// The nearest file that holds a key decides, whichever family it is.
	let files = env_files([
		("./.env", &[("REFINERY_API_KEY", "near-refinery")]),
		("../env.toml", &[("OPENAI_API_KEY", "far-openai")]),
	]);
	assert_eq!(loaded(None, None, &files, &none).api_key, "near-refinery");

	// What is exported stands over every file, variable by variable.
	let files = env_files([
		(
			"./env.toml",
			&[("GROQ_API_KEY", "near"), ("BRAVE_API_KEY", "near-brave")],
		),
		("../.env.yaml", &[("TAVILY_API_KEY", "far-tavily")]),
	]);
	let shell = vars(&[("GROQ_API_KEY", "shell"), ("BRAVE_API_KEY", "shell-brave")]);
	let env = loaded(None, None, &files, &shell);
	assert_eq!(env.api_key, "shell");
	assert_eq!(env.source, "GROQ_API_KEY");
	assert!(!env.source_is_project);
	assert_eq!(env.keys.brave.as_deref(), Some("shell-brave"));
	assert_eq!(env.keys.tavily.as_deref(), Some("far-tavily"));
}

#[test]
fn a_lookup_key_left_blank_in_a_file_is_no_key() {
	let files = env_files([
		(
			"./env.toml",
			&[("BRAVE_API_KEY", "   "), ("TAVILY_API_KEY", "")],
		),
		("../.env", &[("EDGAR_CONTACT", "  ")]),
	]);
	let env = loaded(None, None, &files, &HashMap::new());
	assert!(env.keys.named().is_empty(), "{:?}", env.keys);

	// A config file's `[keys]` stands over both, and what it leaves out is exported first.
	let user = table("[keys]\nbrave = \"file\"\nsam_gov = \"file\"");
	let shell = vars(&[("SAM_GOV_API_KEY", "shell"), ("TAVILY_API_KEY", "shell")]);
	let files = env_files([
		("./env.toml", &[("BRAVE_API_KEY", "near-brave")]),
		("../.env.yaml", &[("TAVILY_API_KEY", "far-tavily")]),
	]);
	let env = loaded(None, Some(&user), &files, &shell);
	assert_eq!(env.keys.brave.as_deref(), Some("file"));
	assert_eq!(env.keys.sam_gov.as_deref(), Some("file"));
	assert_eq!(env.keys.tavily.as_deref(), Some("shell"));
	// With `[keys]` out of the way, an env file's is read.
	let env = loaded(None, None, &files, &HashMap::new());
	assert_eq!(env.keys.brave.as_deref(), Some("near-brave"));
	assert_eq!(env.keys.tavily.as_deref(), Some("far-tavily"));
}

#[test]
fn with_no_key_anywhere_the_model_on_this_machine_is_used() {
	let none = HashMap::new();
	let env = assemble(None, None, &[], &none).unwrap();
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.model, ModelSpec::Local);
	assert_eq!(env.api_key, "local");
	assert!(env.base_url.starts_with("http://127.0.0.1:"));
	assert!(env.base_url.ends_with("/v1"));
	assert_eq!(env.source, "no API key found");
	assert_eq!(env.dialect, None);
	// A small model: eight rounds to a prompt, and a history pruned early.
	assert_eq!(env.budget.max_turns, LOCAL_MAX_TURNS);
	assert_eq!(env.compaction.mode, CompactionMode::Ultra);

	// An env file with nothing the configuration reads is as good as none.
	let files = env_files([("./env.toml", &[("SOMETHING_ELSE", "x")])]);
	let env = loaded(None, None, &files, &none);
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.source, "no API key found");
}

#[test]
fn local_can_be_asked_for_over_a_key_that_is_there() {
	let openai = vars(&[("OPENAI_API_KEY", "k")]);
	// In the environment.
	let forced = vars(&[("OPENAI_API_KEY", "k"), ("REFINERY_PROVIDER", "Local")]);
	let env = loaded(None, None, &[], &forced);
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.source, "REFINERY_PROVIDER=local");
	// In a file.
	let project = table("personal = \"p\"\nprovider = \"local\"");
	let env = loaded(Some(&project), None, &[], &openai);
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.model, ModelSpec::Local);
	assert_eq!(env.source, "project (provider = local)");
	// In the user's file, with the project's settings kept.
	let user = table("provider = \"local\"");
	let project = table("verbosity = \"compact\"\n\n[budget]\nmax_turns = 3");
	let env = loaded(Some(&project), Some(&user), &[], &openai);
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.source, "user (provider = local)");
	assert_eq!(env.budget.max_turns, 3);
	assert_eq!(env.verbosity, Verbosity::Compact);
}

#[test]
fn local_can_be_asked_for_in_any_env_file_on_the_way_up() {
	let none = HashMap::new();
	let files = env_files([
		("./env.toml", &[("GROQ_API_KEY", "g")]),
		("../.env.yaml", &[("REFINERY_PROVIDER", " local ")]),
	]);
	let env = loaded(None, None, &files, &none);
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.source, "REFINERY_PROVIDER in ../.env.yaml");
	assert_eq!(env.dialect, None);
	// The banner names the nearest file that says it.
	let files = env_files([
		("./.env", &[("REFINERY_PROVIDER", "local")]),
		("../.env.yaml", &[("REFINERY_PROVIDER", "local")]),
	]);
	assert_eq!(
		loaded(None, None, &files, &none).source,
		"REFINERY_PROVIDER in ./.env"
	);
	// Anything else is not asking for it.
	let files = env_files([("./.env", &[("REFINERY_PROVIDER", "cloud")])]);
	let env = loaded(None, None, &files, &none);
	assert_eq!(env.provider, Provider::Local);
	assert_eq!(env.source, "no API key found");
}

#[test]
fn a_key_still_wins_when_local_was_not_asked_for() {
	let openai = vars(&[("OPENAI_API_KEY", "k")]);
	let env = loaded(None, None, &[], &openai);
	assert_eq!(env.provider, Provider::OpenAi);
	assert_ne!(env.model, ModelSpec::Local);
}

#[test]
fn the_local_limits_give_way_to_what_the_config_names() {
	let none = HashMap::new();
	let user = table("max_turns = 20\ncompaction = \"balanced\"");
	let env = loaded(None, Some(&user), &[], &none);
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
			std::iter::once(file_in(&dir, ENV_FILE_NAME))
				.chain(VARIABLE_FILES.iter().map(move |name| file_in(&dir, name)))
				.collect::<Vec<_>>()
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
	let project = loaded(Some(&table(servers)), None, &[], &HashMap::new());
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
		&[],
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
		&[],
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
	let files = [env_file("./.env", &to_pairs(&dotenv))];
	let env = loaded(None, None, &files, &HashMap::new());
	assert_eq!(env.source, "OPENAI_API_KEY in ./.env");
	assert!(env.source_is_project);

	// Exported in the shell, the same key is nobody's file here.
	let exported = vars(&[("OPENAI_API_KEY", "sk-from-the-shell")]);
	let env = loaded(None, None, &[], &exported);
	assert_eq!(env.source, "OPENAI_API_KEY");
	assert!(!env.source_is_project);
}

/// A directory tree for the walk: `start/a/b` under `root`, with a sibling beside `start`.
#[cfg(unix)]
fn walked_tree(tag: &str) -> ScopedTempDir {
	let root = ScopedTempDir::new(tag);
	fs::create_dir_all(root.path().join("start/a/b")).unwrap();
	fs::create_dir_all(root.path().join("sibling")).unwrap();
	root
}

#[cfg(unix)]
#[test]
fn every_file_the_walk_finds_is_read_in_its_own_format_nearest_first() {
	let root = walked_tree("formats");
	let start = root.path().join("start");
	for (path, body) in [
		// The nearest directory, in the order the list names them.
		(start.join("a/b/.env"), "GROQ_API_KEY=bare\n"),
		// In TOML a value is a string when it is quoted.
		(
			start.join("a/b/env.toml"),
			"GROQ_API_KEY = \"toml\"\nPORT = \"8080\"\n",
		),
		(start.join("a/b/.env.yaml"), "GROQ_API_KEY: yaml\n"),
		(start.join("a/b/.env.yml"), "GROQ_API_KEY: yml\n"),
		(start.join("a/b/.env.json"), "{\"GROQ_API_KEY\": \"json\"}"),
		(start.join("a/b/env.yaml"), "GROQ_API_KEY: undotted-yaml\n"),
		(
			start.join("a/b/env.json"),
			"{\"GROQ_API_KEY\": \"undotted-json\"}",
		),
		(start.join("a/b/.env.local"), "GROQ_API_KEY=local\n"),
		// A directory up: another format, and templates that are never read.
		(
			start.join("a/.env.toml.example"),
			"personal = \"template\"\n",
		),
		(
			start.join("a/env.toml.sample"),
			"GROQ_API_KEY = \"template\"\n",
		),
		(
			start.join("a/.env.yaml.example"),
			"GROQ_API_KEY: template\n",
		),
		(start.join("a/env.yml"), "DEEPSEEK_API_KEY: deepseek\n"),
		(start.join("a/.env"), "DEEPSEEK_API_KEY=dotenv\n"),
		(start.join("env.json"), "{\"MISTRAL_API_KEY\": \"two-up\"}"),
		// A sibling's, which is not on the way up.
		(
			root.path().join("sibling/.env"),
			"REFINERY_API_KEY=sibling\n",
		),
		// And `.env.toml`, the settings file, which is not read for variables.
		(
			start.join(".env.toml"),
			"GROQ_API_KEY = \"settings-file\"\n",
		),
	] {
		fs::write(path, body).unwrap();
	}

	let here = start.join("a/b");
	let dirs: Vec<PathBuf> = search_dirs(&here).collect();
	let files = read_env_files(&dirs, &here).unwrap();
	let labels: Vec<&str> = files.iter().map(|file| file.label.as_str()).collect();
	assert_eq!(
		labels,
		[
			"./.env.local",
			"./.env.yaml",
			"./.env.yml",
			"./.env.json",
			"./env.toml",
			"./env.yaml",
			"./env.json",
			"./.env",
			"../env.yml",
			"../.env",
			"../../env.json",
		],
		"{labels:?}"
	);
	// Each one came out in its own format.
	assert_eq!(files[0].vars["GROQ_API_KEY"], "local");
	assert_eq!(files[1].vars["GROQ_API_KEY"], "yaml");
	assert_eq!(files[3].vars["GROQ_API_KEY"], "json");
	assert_eq!(files[4].vars["GROQ_API_KEY"], "toml");
	assert_eq!(files[4].vars["PORT"], "8080");
	assert_eq!(files[8].vars["DEEPSEEK_API_KEY"], "deepseek");
	assert_eq!(files[10].vars["MISTRAL_API_KEY"], "two-up");

	// Put together: the first file in the nearest directory holds the key, and the banner
	// names it; nothing from a template, a sibling or the settings file got in.
	let env = loaded(None, None, &files, &HashMap::new());
	assert_eq!(env.api_key, "local");
	assert_eq!(env.source, "GROQ_API_KEY in ./.env.local");
	assert!(env.source_is_project);
}

#[cfg(unix)]
#[test]
fn an_env_file_s_link_is_followed_only_to_a_file_of_that_real_name() {
	use std::os::unix::fs::symlink;

	let root = walked_tree("symlink-env");
	let start = root.path().join("start");
	let here = start.join("a/b");
	fs::create_dir_all(root.path().join("kept")).unwrap();
	fs::write(root.path().join("kept/.env"), "DEEPSEEK_API_KEY=real\n").unwrap();
	symlink(root.path().join("kept/.env"), here.join(".env")).unwrap();
	// A real-looking name must not lead to a template, or to a file of another name.
	fs::write(
		root.path().join("kept/.env.yaml.example"),
		"GROQ_API_KEY: template\n",
	)
	.unwrap();
	symlink(
		root.path().join("kept/.env.yaml.example"),
		here.join(".env.yaml"),
	)
	.unwrap();
	fs::write(
		root.path().join("kept/elsewhere"),
		"GROQ_API_KEY=other-name\n",
	)
	.unwrap();
	symlink(root.path().join("kept/elsewhere"), here.join(".env.yml")).unwrap();

	let dirs: Vec<PathBuf> = search_dirs(&here).collect();
	let files = read_env_files(&dirs, &here).unwrap();
	let labels: Vec<&str> = files.iter().map(|file| file.label.as_str()).collect();
	assert_eq!(labels, ["./.env"], "{labels:?}");
	assert_eq!(files[0].vars["DEEPSEEK_API_KEY"], "real");
}

#[cfg(unix)]
#[test]
fn a_file_that_is_not_valid_in_its_format_stops_the_start_naming_itself() {
	let root = walked_tree("invalid-env");
	let here = root.path().join("start/a/b");
	for (name, body, says) in [
		(
			"env.toml",
			"GROQ_API_KEY = \"unterminated\n",
			"invalid env file",
		),
		(".env.yaml", "A: [unclosed\n", "line "),
		(".env.json", "{not json}", "invalid env file"),
	] {
		fs::write(here.join(name), body).unwrap();
		let dirs: Vec<PathBuf> = search_dirs(&here).collect();
		let said = read_env_files(&dirs, &here).unwrap_err().to_string();
		assert!(said.contains("invalid env file at '"), "{name}: {said}");
		assert!(said.contains(name), "{name}: {said}");
		assert!(said.contains(says), "{name}: {said}");
		assert!(said.contains("a/b"), "{name}: {said}");
		fs::remove_file(here.join(name)).unwrap();
	}
	// A `.env` line that is not `KEY=value` is skipped, as every dotenv loader skips it.
	fs::write(here.join(".env"), "not a line\nGROQ_API_KEY=fine\n").unwrap();
	let dirs: Vec<PathBuf> = search_dirs(&here).collect();
	let files = read_env_files(&dirs, &here).unwrap();
	assert_eq!(files[0].vars["GROQ_API_KEY"], "fine");
}

#[cfg(unix)]
#[test]
fn the_walk_stops_before_a_directory_everyone_can_write_in() {
	use std::os::unix::fs::PermissionsExt;

	let root = ScopedTempDir::new("world-writable");
	// `root/shared/start/a`, with `shared` everybody's, as `/tmp` is.
	let shared = root.path().join("shared");
	let start = shared.join("start/a");
	fs::create_dir_all(&start).unwrap();
	fs::write(
		root.path().join(".env"),
		"REFINERY_API_KEY=above-the-shared-one\n",
	)
	.unwrap();
	fs::write(shared.join(".env"), "REFINERY_API_KEY=anybodys\n").unwrap();
	fs::write(shared.join("start/.env"), "REFINERY_API_KEY=the-projects\n").unwrap();
	fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();

	let env_files_in = |from: &Path| -> Vec<PathBuf> {
		search_dirs(from)
			.flat_map(|dir| {
				VARIABLE_FILES
					.iter()
					.filter_map(move |name| file_in(&dir, name))
					.collect::<Vec<_>>()
			})
			.collect()
	};
	// The walk goes up from `a` to `start` and no further: what is in `shared` is anybody's.
	assert_eq!(env_files_in(&start), [shared.join("start/.env")]);
	// Started inside the shared directory itself, nothing there is read either.
	assert_eq!(search_dirs(&shared).count(), 0);

	// A directory only its owner, or the owner and a group, can write in is walked through: it
	// is everybody's that is anybody's.
	fs::set_permissions(&shared, fs::Permissions::from_mode(0o775)).unwrap();
	assert!(env_files_in(&start).contains(&shared.join("start/.env")));
	assert_eq!(
		env_files_in(&shared),
		[shared.join(".env"), root.path().join(".env")]
	);
	fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).unwrap();
	assert_eq!(
		env_files_in(&start),
		[
			shared.join("start/.env"),
			shared.join(".env"),
			root.path().join(".env"),
		]
	);
	// Started at the top of it, the walk goes on to what is above it.
	assert_eq!(
		env_files_in(&shared),
		[shared.join(".env"), root.path().join(".env")]
	);
}

#[cfg(unix)]
#[test]
fn the_walk_never_reaches_the_home_directory_or_past_seven_steps() {
	let home = std::env::home_dir().unwrap();
	// One directory under the home: the home itself is not searched.
	let dirs: Vec<PathBuf> = search_dirs(&home.join("a")).collect();
	assert_eq!(dirs, [home.join("a")], "{dirs:?} vs {home:?}");
	// Deeper than that, at most seven steps up.
	let dirs: Vec<PathBuf> =
		search_dirs(&home.join("one/two/three/four/five/a/b/c")).collect();
	assert_eq!(dirs.len(), MAX_ANCESTOR_DEPTH, "{dirs:?}");
	assert!(
		dirs.iter()
			.all(|dir| dir.starts_with(&home) && dir != &home),
		"{dirs:?}"
	);
}
