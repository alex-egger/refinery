//! How [`Env::new`] assembles a configuration.
//!
//! Settings such as `[budget]` or `[swarm]` layer: the user's config file first, then the
//! project's `.env.toml` on top of it. The key does not, since only one can be used. The first
//! place that holds one decides the provider, in this order:
//!
//! 1. `REFINERY_API_KEY` in the environment, then in a `.env` file.
//! 2. The project's `.env.toml` (`personal` and `or_url`).
//! 3. `OPENAI_API_KEY`, then `ANTHROPIC_API_KEY`, beside a `.env` file in the project. The same
//!    variable already exported wins over the file's.
//! 4. The user's config file: `config.toml` in refinery's config directory, or `~/.env.toml`.
//! 5. `OPENAI_API_KEY`, then `ANTHROPIC_API_KEY`, already in the environment.
//! 6. None of those: the model on this machine ([`crate::loop_v1::local`]), which needs no key.
//!    `provider = "local"` in a file, or `REFINERY_PROVIDER=local`, goes straight there.
//!
//! `REFINERY_IMAGE_MODEL` names the image model `image_gen` draws with in the cloud, for one
//! shell, over the `image_model` of a config file.
//!
//! The keys for the lookups are in a `[keys]` table, which layers like any other setting. One
//! the files leave out can be exported under its own name, `BRAVE_API_KEY` for `brave`, or
//! stand in the project's `.env`. A key is named in output and never printed.
//!
//! The exported keys come last on purpose: they sit in a shell for every tool to share, and
//! should not quietly replace a provider this one was pointed at. `REFINERY_API_KEY` and a
//! project's files are this tool's own, so they win.
//!
//! The project's files are the ones in the current directory or its parents: at most
//! [`MAX_ANCESTOR_DEPTH`] levels up, and never above the home directory.

use std::{
	collections::HashMap,
	env, fs,
	path::{Path, PathBuf},
};

use super::{ENV_FILE_NAME, Env, MAX_ANCESTOR_DEPTH, Provider, file_in, normalize_table};
use crate::loop_v1::paths::CanonicalizeExt;
use crate::{
	Result,
	loop_v1::{
		agent::prune::{CompactionConfig, CompactionMode},
		local,
		model::ModelSpec,
	},
};

/// Tool rounds one prompt gets from the model on this machine. It loses the thread sooner than a
/// large one, and every round re-reads the whole prompt.
const LOCAL_MAX_TURNS: usize = 8;

const DOTENV_FILE_NAME: &str = ".env";

/// One family of variables: a key, the address beside it, and the model beside it.
struct Family {
	key: &'static str,
	url: &'static str,
	model: &'static str,
	/// The provider, or `None` when the key and the address decide.
	provider: Option<Provider>,
}

const REFINERY: Family = Family {
	key: "REFINERY_API_KEY",
	url: "REFINERY_BASE_URL",
	model: "REFINERY_MODEL",
	provider: None,
};
const OPENAI: Family = Family {
	key: "OPENAI_API_KEY",
	url: "OPENAI_BASE_URL",
	model: "OPENAI_MODEL",
	provider: Some(Provider::OpenAi),
};
const ANTHROPIC: Family = Family {
	key: "ANTHROPIC_API_KEY",
	url: "ANTHROPIC_BASE_URL",
	model: "ANTHROPIC_MODEL",
	provider: Some(Provider::Anthropic),
};

/// Somewhere variables can be read from.
trait Vars {
	/// The value of `name`, when it is set to something other than whitespace.
	fn get(&self, name: &str) -> Option<String>;
}

impl Vars for HashMap<String, String> {
	fn get(&self, name: &str) -> Option<String> {
		self.get(name).filter(|v| !v.trim().is_empty()).cloned()
	}
}

/// A file's table, read for one variable: a string that says something.
impl Vars for Option<&toml::Table> {
	fn get(&self, name: &str) -> Option<String> {
		(*self)?
			.get(name)?
			.as_str()
			.filter(|v| !v.trim().is_empty())
			.map(str::to_string)
	}
}

/// The variables already exported into the process.
struct Exported;

impl Vars for Exported {
	fn get(&self, name: &str) -> Option<String> {
		env::var(name).ok().filter(|v| !v.trim().is_empty())
	}
}

/// A key, with the address and model that were beside it.
struct Credential {
	provider: Provider,
	api_key: String,
	/// Empty when the provider's own address is used.
	base_url: String,
	/// A model named beside the key. A config file's model is read from the [`Env`] instead.
	model: Option<String>,
	from_file: bool,
	/// How the banner names it: `OPENAI_API_KEY`, `./.env.toml`.
	source: String,
}

/// Find the configuration around the current directory and put it together.
pub(super) fn load() -> Result<Env> {
	let cwd = env::current_dir()?.canonicalize_plain()?;
	let dirs: Vec<PathBuf> = search_dirs(&cwd).collect();
	let project = dirs.iter().find_map(|dir| file_in(dir, ENV_FILE_NAME));
	let dotenv = dirs.iter().find_map(|dir| file_in(dir, DOTENV_FILE_NAME));

	// The user's file first, so that a broken one is reported before a project's.
	let user = user_config_path().map(read_table).transpose()?;
	let project = project.map(read_table).transpose()?;
	let dotenv = match dotenv {
		Some(path) => {
			let vars = read_dotenv(&path)?;
			Some((path, vars))
		}
		None => None,
	};
	let label = |path: &Path| display_path(path, &cwd);
	let project = project.map(|(path, table)| (label(&path), table));
	let user = user.map(|(path, table)| (label(&path), table));
	let dotenv = dotenv.map(|(path, vars)| (label(&path), vars));
	assemble(
		project
			.as_ref()
			.map(|(label, table)| (label.as_str(), table)),
		user.as_ref().map(|(label, table)| (label.as_str(), table)),
		dotenv.as_ref().map(|(label, vars)| (label.as_str(), vars)),
		&Exported,
	)
}

/// Put a configuration together from what was found, in the order the module docs list.
fn assemble(
	project: Option<(&str, &toml::Table)>,
	user: Option<(&str, &toml::Table)>,
	dotenv: Option<(&str, &HashMap<String, String>)>,
	exported: &dyn Vars,
) -> Result<Env> {
	// Settings layer: the user's file, then the project's on top of it.
	let mut table = user.map(|(_, t)| t.clone()).unwrap_or_default();
	if let Some((_, over)) = project {
		merge(&mut table, over.clone());
	}
	let model_named = table.contains_key("model");
	let turns_named = table.contains_key("max_turns")
		|| table
			.get("budget")
			.is_some_and(|budget| budget.get("max_turns").is_some());
	let compaction_named =
		table.contains_key("compaction") || table.contains_key("compaction_mode");
	let mut env = Env::from_table(table)?;
	// A key the files do not name can be exported, or stand in the project's `.env`.
	for (name, variable) in crate::loop_v1::dotenv::Keys::VARIABLES {
		if env.keys.get(name).is_none()
			&& let Some(value) = exported
				.get(variable)
				.or_else(|| dotenv.and_then(|(_, vars)| vars.get(variable).cloned()))
		{
			env.keys.set(name, value);
		}
	}
	// The image model can be named for one shell.
	if let Some(model) = exported.get("REFINERY_IMAGE_MODEL") {
		env.image_model = Some(model);
	}

	// The key does not layer: the first place that holds one decides.
	let file = |found: Option<(&str, &toml::Table)>| {
		found.and_then(|(path, table)| from_file(path, table))
	};
	let ambient = || {
		from_env(&OPENAI, exported, dotenv).or_else(|| from_env(&ANTHROPIC, exported, dotenv))
	};
	// `provider = "local"` in a file, or `REFINERY_PROVIDER=local`, asks for the model on this
	// machine whether or not a key turns up.
	let asked_local = |vars: &dyn Vars| {
		vars.get("REFINERY_PROVIDER")
			.is_some_and(|value| value.trim().eq_ignore_ascii_case("local"))
	};
	let in_a_file =
		|found: Option<(&str, &toml::Table)>| asked_local(&found.map(|(_, table)| table));
	let forced_local = env.provider == Provider::Local
		|| asked_local(exported)
		|| dotenv.is_some_and(|(_, vars)| asked_local(vars))
		|| in_a_file(project)
		|| in_a_file(user);
	let credential = from_env(&REFINERY, exported, dotenv)
		.or_else(|| file(project))
		.or_else(|| if dotenv.is_some() { ambient() } else { None })
		.or_else(|| file(user))
		.or_else(ambient)
		.filter(|_| !forced_local);
	let Some(credential) = credential else {
		return Ok(on_this_machine(
			env,
			if forced_local {
				local_was_asked_in(project, user, exported, dotenv)
			} else {
				"no API key found".to_string()
			},
			turns_named,
			compaction_named,
		));
	};

	env.provider = credential.provider;
	env.api_key = credential.api_key;
	env.base_url = credential.base_url;
	env.model = if let Some(id) = credential.model {
		ModelSpec::Custom(id)
	} else if credential.from_file
		|| (model_named && matches!(env.model, ModelSpec::Custom(_)))
	{
		// A file's model stands beside its key, and so does a model ID set beside other
		// settings when the key is the provider's own.
		env.model.clone()
	} else {
		credential.provider.default_model()
	};
	env.source = credential.source;
	Ok(env)
}

/// The configuration for the model on this machine: no key, the server's address, the settings as
/// they were layered, and, where nothing named them, the limits of a small model.
fn on_this_machine(
	mut env: Env,
	source: String,
	turns_named: bool,
	compaction_named: bool,
) -> Env {
	env.provider = Provider::Local;
	env.api_key = "local".into();
	env.base_url = local::base_url();
	env.model = ModelSpec::Local;
	env.source = source;
	if !turns_named {
		env.budget.max_turns = LOCAL_MAX_TURNS;
	}
	// Every turn is read whole again, so the history is kept short by default.
	if !compaction_named {
		env.compaction = CompactionConfig::for_mode(CompactionMode::Ultra);
	}
	env
}

/// How the banner says where the model on this machine was asked for.
fn local_was_asked_in(
	project: Option<(&str, &toml::Table)>,
	user: Option<(&str, &toml::Table)>,
	exported: &dyn Vars,
	dotenv: Option<(&str, &HashMap<String, String>)>,
) -> String {
	let named = |found: Option<(&str, &toml::Table)>| {
		found
			.filter(|(_, table)| table.contains_key("provider"))
			.map(|(label, _)| format!("{label} (provider = local)"))
	};
	exported
		.get("REFINERY_PROVIDER")
		.map(|_| "REFINERY_PROVIDER=local".to_string())
		.or_else(|| named(project))
		.or_else(|| named(user))
		.or_else(|| {
			dotenv
				.filter(|(_, vars)| vars.contains_key("REFINERY_PROVIDER"))
				.map(|(label, _)| format!("REFINERY_PROVIDER in {label}"))
		})
		.unwrap_or_else(|| "provider = local".to_string())
}

/// Read the family from one place. Whatever is missing there stays missing: nothing is borrowed
/// from another place, so a key is never sent to an address that some other file chose.
fn take(family: &Family, vars: &dyn Vars) -> Option<Credential> {
	let api_key = vars.get(family.key)?;
	let base_url = vars.get(family.url).unwrap_or_default();
	Some(Credential {
		provider: family
			.provider
			.unwrap_or_else(|| Provider::for_key(&api_key, &base_url)),
		api_key,
		base_url,
		model: vars.get(family.model),
		from_file: false,
		source: String::new(),
	})
}

/// The family in the environment, or beside it in the project's `.env`. An exported variable
/// always wins over the same one in the file.
fn from_env(
	family: &Family,
	exported: &dyn Vars,
	dotenv: Option<(&str, &HashMap<String, String>)>,
) -> Option<Credential> {
	if let Some(mut found) = take(family, exported) {
		found.source = family.key.to_string();
		return Some(found);
	}
	if let Some((label, vars)) = dotenv
		&& let Some(mut found) = take(family, vars)
	{
		found.source = format!("{} in {label}", family.key);
		return Some(found);
	}
	None
}

/// The key in a config file, if it holds one.
fn from_file(label: &str, table: &toml::Table) -> Option<Credential> {
	let text = |name: &str| match table.get(name) {
		Some(toml::Value::String(value)) => Some(value.trim()),
		_ => None,
	};
	let api_key = text("personal").or_else(|| text("api_key"))?.to_string();
	if api_key.is_empty() {
		return None;
	}
	let base_url = text("or_url")
		.or_else(|| text("base_url"))
		.unwrap_or_default()
		.to_string();
	Some(Credential {
		provider: table
			.get("provider")
			.and_then(|value| value.clone().try_into().ok())
			.unwrap_or_else(|| Provider::for_key(&api_key, &base_url)),
		api_key,
		base_url,
		model: None,
		from_file: true,
		source: label.to_string(),
	})
}

/// The current directory and its parents, for at most [`MAX_ANCESTOR_DEPTH`] steps and never
/// above the home directory: the files there belong to the user, not to a project.
fn search_dirs(cwd: &Path) -> impl Iterator<Item = PathBuf> + '_ {
	let home = env::home_dir();
	cwd.ancestors()
		.take_while(move |dir| home.as_deref() != Some(*dir))
		.take(MAX_ANCESTOR_DEPTH)
		.map(Path::to_path_buf)
}

/// The user's config file: `config.toml` in refinery's config directory, or the older `~/.env.toml`.
fn user_config_path() -> Option<PathBuf> {
	let path = user_config_dir()?.join("config.toml");
	path.is_file()
		.then_some(path)
		.or_else(|| env::home_dir().and_then(|home| file_in(&home, ENV_FILE_NAME)))
}

/// Where this OS keeps a user's config: `%APPDATA%\refinery`, `~/Library/Application Support/refinery`,
/// or `$XDG_CONFIG_HOME/refinery` (`~/.config/refinery`).
pub(crate) fn user_config_dir() -> Option<PathBuf> {
	let dir = if cfg!(windows) {
		env::var_os("APPDATA").map(PathBuf::from)
	} else if cfg!(target_os = "macos") {
		env::home_dir().map(|home| home.join("Library").join("Application Support"))
	} else {
		env::var_os("XDG_CONFIG_HOME")
			.filter(|value| !value.is_empty())
			.map(PathBuf::from)
			.or_else(|| env::home_dir().map(|home| home.join(".config")))
	}?;
	Some(dir.join("refinery"))
}

/// Where this OS keeps a user's data: `%LOCALAPPDATA%\refinery`, `~/Library/Application Support/refinery`,
/// or `$XDG_DATA_HOME/refinery` (`~/.local/share/refinery`).
pub(crate) fn user_data_dir() -> Option<PathBuf> {
	let dir = if cfg!(windows) {
		env::var_os("LOCALAPPDATA").map(PathBuf::from)
	} else if cfg!(target_os = "macos") {
		env::home_dir().map(|home| home.join("Library").join("Application Support"))
	} else {
		env::var_os("XDG_DATA_HOME")
			.filter(|value| !value.is_empty())
			.map(PathBuf::from)
			.or_else(|| env::home_dir().map(|home| home.join(".local").join("share")))
	}?;
	Some(dir.join("refinery"))
}

fn read_table(path: PathBuf) -> Result<(PathBuf, toml::Table)> {
	let text = read_text(&path)?;
	let table = toml::from_str(&text)
		.map_err(|e| format!("invalid config at '{}': {e}", path.display()))?;
	Ok((path, normalize_table(table)))
}

fn read_dotenv(path: &Path) -> Result<HashMap<String, String>> {
	Ok(parse_dotenv(&read_text(path)?))
}

fn read_text(path: &Path) -> Result<String> {
	let raw = fs::read_to_string(path)
		.map_err(|e| format!("failed to read '{}': {e}", path.display()))?;
	// Notepad leaves a byte-order mark at the top of the file.
	Ok(raw.trim_start_matches('\u{feff}').to_string())
}

/// Layer `over` onto `base`: tables merge key by key, and anything else is replaced.
fn merge(base: &mut toml::Table, over: toml::Table) {
	for (key, value) in over {
		match (base.get_mut(&key), value) {
			(Some(toml::Value::Table(under)), toml::Value::Table(top)) => merge(under, top),
			(_, value) => {
				base.insert(key, value);
			}
		}
	}
}

/// `KEY=value` lines, the way other dotenv loaders read them: blank lines and `#` comments are
/// skipped, `export` is allowed, quotes are dropped, and an unquoted value ends at a ` #`.
/// A line that is none of those is skipped rather than failing the startup.
fn parse_dotenv(text: &str) -> HashMap<String, String> {
	let mut vars = HashMap::new();
	for line in text.lines() {
		let line = line.trim();
		if line.is_empty() || line.starts_with('#') {
			continue;
		}
		let line = match line.split_once([' ', '\t']) {
			Some(("export", rest)) => rest.trim_start(),
			_ => line,
		};
		let Some((key, value)) = line.split_once('=') else {
			continue;
		};
		let key = key.trim();
		if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
			continue;
		}
		vars.entry(key.to_string())
			.or_insert_with(|| parse_value(value));
	}
	vars
}

fn parse_value(raw: &str) -> String {
	let raw = raw.trim();
	if let Some(quoted) = raw.strip_prefix('"') {
		let end = unquoted_end(quoted, '"');
		return unescape(&quoted[..end]);
	}
	if let Some(quoted) = raw.strip_prefix('\'') {
		let end = unquoted_end(quoted, '\'');
		return quoted[..end].to_string();
	}
	// An unquoted value ends at a comment. A `#` glued to the text is part of it.
	let comment = raw
		.char_indices()
		.skip(1)
		.find(|(at, c)| c.is_whitespace() && raw[*at..].trim_start().starts_with('#'))
		.map(|(at, _)| at);
	match comment {
		Some(at) => raw[..at].trim_end(),
		None => raw,
	}
	.to_string()
}

/// Where the closing quote is: the first one that no backslash introduces.
fn unquoted_end(quoted: &str, quote: char) -> usize {
	let mut escaped = false;
	for (at, c) in quoted.char_indices() {
		match (c, escaped) {
			('\\', false) => escaped = true,
			(c, false) if c == quote => return at,
			_ => escaped = false,
		}
	}
	quoted.len()
}

fn unescape(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	let mut chars = text.chars();
	while let Some(c) = chars.next() {
		if c != '\\' {
			out.push(c);
			continue;
		}
		match chars.next() {
			Some('n') => out.push('\n'),
			Some('t') => out.push('\t'),
			Some(other) => {
				out.push('\\');
				out.push(other);
			}
			None => out.push('\\'),
		}
	}
	out
}

/// A path as a person would type it: `./` inside the current directory, `~/` inside the home.
fn display_path(path: &Path, cwd: &Path) -> String {
	if let Ok(relative) = path.strip_prefix(cwd) {
		return format!("./{}", relative.display());
	}
	if let Some(home) = env::home_dir()
		&& let Ok(relative) = path.strip_prefix(home)
	{
		return format!("~/{}", relative.display());
	}
	path.display().to_string()
}

/// Where an API key can be put, for a session that cannot use the model on this machine.
pub(crate) fn key_lookup_message() -> String {
	let config_dir = user_config_dir()
		.map(|dir| dir.display().to_string())
		.unwrap_or_else(|| "<config directory>".to_string());
	format!(
		"an API key goes in one of these places, and the first one that holds one is used:\n  \
		REFINERY_API_KEY           in the environment, then in a .env file\n  \
		.env.toml                  in this directory or its parents\n  \
		OPENAI_API_KEY             in a .env file in this project\n  \
		ANTHROPIC_API_KEY\n  \
		config.toml or ~/.env.toml in {config_dir}, then in the home directory\n  \
		OPENAI_API_KEY             in the environment\n  \
		ANTHROPIC_API_KEY\n\n\
		The quickest way in is `export OPENAI_API_KEY=...` or `export ANTHROPIC_API_KEY=...`. \
		For a specific endpoint, copy .env.toml.example to .env.toml and fill it in."
	)
}

#[cfg(test)]
mod tests {
	use super::*;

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
		assert_eq!(env.verbosity, crate::loop_v1::tui::Verbosity::Compact);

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
		assert_eq!(env.verbosity, crate::loop_v1::tui::Verbosity::Compact);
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
}
