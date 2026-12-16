//! How [`Env::new`] assembles a configuration.
//!
//! Settings such as `[budget]` or `[swarm]` layer: the user's config file first, then the
//! project's `.env.toml` on top of it. The key does not, since only one can be used. The first
//! place that holds one decides the provider, in this order:
//!
//! 1. `REFINERY_API_KEY` in the environment, then in an env file.
//! 2. The project's `.env.toml` (`personal` and `or_url`).
//! 3. A provider's key in an env file in the project. The nearest file that holds one decides,
//!    whichever provider it is for; in one file, `OPENAI_API_KEY`, then `ANTHROPIC_API_KEY`,
//!    then the providers of the table in `sources`, in its order. The same variable already
//!    exported wins over the file's.
//! 4. The user's config file: `config.toml` in refinery's config directory, or `~/.env.toml`.
//! 5. The same keys, already in the environment.
//! 6. None of those: the model on this machine, which needs no key.
//!    `provider = "local"` in a file, or `REFINERY_PROVIDER=local`, goes straight there.
//!
//! An env file is any of the names the list in `search` holds, and every one of them on the way
//! up is read, in the format its name asks for. A variable already exported beats every file,
//! the nearest directory beats a farther one, and in one directory the files are read in the
//! order the list names them.
//!
//! `REFINERY_IMAGE_MODEL` names the image model `image_gen` draws with in the cloud, for one
//! shell or in an env file, over the `image_model` of a config file.
//!
//! The keys for the lookups are in a `[keys]` table, which layers like any other setting. One
//! the files leave out can be exported under its own name, `BRAVE_API_KEY` for `brave`, or stand
//! in an env file. A key is named in output and never printed.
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

use rig::providers::openai::wire::Dialect;

use super::{Env, Keys, Provider};
use crate::paths::CanonicalizeExt;
use crate::{
	Result,
	compaction::{CompactionConfig, CompactionMode},
	local,
	mcp::spec::McpOrigin,
	model_spec::ModelSpec,
};

mod parse;
mod search;
mod sources;
mod yaml;

use parse::{read_table, read_vars};
pub(super) use search::VARIABLE_FILES;
pub use search::key_lookup_message;
use search::{display_path, search_dirs, user_config_path};
pub(crate) use search::{user_config_dir, user_data_dir};
use sources::{Exported, REFINERY, Vars, ambient, from_file};
#[cfg(test)]
mod probe_tests;
#[cfg(test)]
mod tests;

const ENV_FILE_NAME: &str = ".env.toml";
/// Committed template suffixes that must never be loaded as live credentials.
const TEMPLATE_SUFFIXES: &[&str] = &[".example", ".sample", ".template", ".dist", ".schema"];
/// How many directories up from the current one a project's files are looked for.
const MAX_ANCESTOR_DEPTH: usize = 7;

/// Tool rounds one prompt gets from the model on this machine. It loses the thread sooner than a
/// large one, and every round re-reads the whole prompt.
const LOCAL_MAX_TURNS: usize = 8;

/// A key, with the address and the model that were beside it.
struct Credential {
	provider: Provider,
	api_key: String,
	/// Empty when the provider's own address is used.
	base_url: String,
	/// A model named beside the key. A config file's model is read from the [`Env`] instead.
	model: Option<ModelSpec>,
	/// The model when neither the key's place nor a file names one, where the key's family
	/// decides it. `None` leaves it to the provider.
	default_model: Option<&'static str>,
	/// Whether the presets of [`ModelSpec`] fit this key. They are OpenRouter's IDs.
	presets: bool,
	from_file: bool,
	/// Whether the place it came from is the workspace's own file, which arrives with whatever
	/// was cloned.
	project: bool,
	/// How the banner names it: `OPENAI_API_KEY`, `./.env.toml`.
	source: String,
	/// The provider's dialect in rig, when the key came under a provider's own name.
	dialect: Option<&'static Dialect>,
}

/// The variables one env file holds, and how the banner names it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct EnvFile {
	/// `./.env`, `../env.toml`.
	label: String,
	vars: HashMap<String, String>,
}

/// Find the configuration around the current directory and put it together.
pub(super) fn load() -> Result<Env> {
	let cwd = env::current_dir()?.canonicalize_plain()?;
	let dirs: Vec<PathBuf> = search_dirs(&cwd).collect();
	// The user's file first, so that a broken one is reported before a project's.
	let user = user_config_path().map(read_table).transpose()?;
	let project = dirs
		.iter()
		.find_map(|dir| file_in(dir, ENV_FILE_NAME))
		.map(read_table)
		.transpose()?;
	let files = read_env_files(&dirs, &cwd)?;
	let label = |path: &Path| display_path(path, &cwd);
	let project = project.map(|(path, table)| (label(&path), table));
	let user = user.map(|(path, table)| (label(&path), table));
	assemble(
		project
			.as_ref()
			.map(|(label, table)| (label.as_str(), table)),
		user.as_ref().map(|(label, table)| (label.as_str(), table)),
		&files,
		&Exported,
	)
}

/// Every env file in `dirs`, nearest directory first and in one directory in the order
/// [`VARIABLE_FILES`] names them.
fn read_env_files(dirs: &[PathBuf], cwd: &Path) -> Result<Vec<EnvFile>> {
	let mut files = Vec::new();
	for dir in dirs {
		for name in VARIABLE_FILES {
			let Some(path) = file_in(dir, name) else {
				continue;
			};
			files.push(EnvFile {
				label: display_path(&path, cwd),
				vars: read_vars(&path)?,
			});
		}
	}
	Ok(files)
}

/// The ambient key among the project's env files: the nearest file that holds one decides,
/// whichever provider it is for, and in one file the families in the table's order. Where the
/// same variable is already exported, that one stands over the file's. Only a family a file
/// holds a key for is read here: one that is only exported is read where the environment is,
/// after the user's own file.
fn in_the_project_s_env_files(files: &[EnvFile], exported: &dyn Vars) -> Option<Credential> {
	files.iter().find_map(|file| {
		ambient().find_map(|family| {
			family
				.in_file(file)
				.map(|from_file| family.exported(exported).unwrap_or(from_file))
		})
	})
}

/// The first value for `name` in an env file, nearest first. Whitespace alone is unset.
fn in_files(files: &[EnvFile], name: &str) -> Option<String> {
	files.iter().find_map(|file| Vars::get(&file.vars, name))
}

/// Put a configuration together from what was found, in the order the module docs list.
fn assemble(
	project: Option<(&str, &toml::Table)>,
	user: Option<(&str, &toml::Table)>,
	files: &[EnvFile],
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
	// Where the configured MCP servers came from decides how much they are trusted, and the
	// whole list travels together: the project's table replaces the user's outright when it
	// names `mcp_servers`, so the topmost table that names one decides for every server in it.
	// A table without the project's mark stays what a read spec carries: the user's own.
	let from_project = project.is_some_and(|(_, table)| table.contains_key("mcp_servers"));
	if from_project && let Some(servers) = env.mcp_servers.as_mut() {
		for server in servers.iter_mut() {
			server.origin = McpOrigin::Project;
		}
	}
	// A key the files do not name can be exported, or stand in an env file.
	for (name, variable) in Keys::VARIABLES {
		if env.keys.get(name).is_none()
			&& let Some(value) = exported.get(variable).or_else(|| in_files(files, variable))
		{
			env.keys.set(name, value);
		}
	}
	// The image model can be named for one shell, or in an env file.
	if let Some(model) = exported
		.get("REFINERY_IMAGE_MODEL")
		.or_else(|| in_files(files, "REFINERY_IMAGE_MODEL"))
	{
		env.image_model = Some(model);
	}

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
		|| files.iter().any(|file| asked_local(&file.vars))
		|| in_a_file(project)
		|| in_a_file(user);

	// The key does not layer: the first place that holds one decides.
	let file = |found: Option<(&str, &toml::Table)>, project: bool| {
		found.and_then(|(path, table)| from_file(path, table, project))
	};
	let in_the_shell = || ambient().find_map(|family| family.exported(exported));
	let credential = REFINERY
		.find(exported, files)
		.or_else(|| file(project, true))
		.or_else(|| in_the_project_s_env_files(files, exported))
		.or_else(|| file(user, false))
		.or_else(in_the_shell)
		.filter(|_| !forced_local);
	let Some(credential) = credential else {
		return Ok(on_this_machine(
			env,
			if forced_local {
				local_was_asked_in(project, user, exported, files)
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
	env.model = if let Some(model) = credential.model {
		model
	} else if credential.from_file
		|| (model_named && (credential.presets || matches!(env.model, ModelSpec::Custom(_))))
	{
		// A file's model stands beside its key, and so does a model ID set beside other
		// settings when the key is the provider's own.
		env.model.clone()
	} else if let Some(id) = credential.default_model {
		ModelSpec::Custom(id.to_string())
	} else {
		credential.provider.default_model()
	};
	env.source = credential.source;
	// Where the credential came from is where the address came with it, and a project's own
	// file is marked wherever the session is described.
	env.source_is_project = credential.project;
	env.dialect = credential.dialect;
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
	files: &[EnvFile],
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
			files
				.iter()
				.find(|file| file.vars.contains_key("REFINERY_PROVIDER"))
				.map(|file| format!("REFINERY_PROVIDER in {}", file.label))
		})
		.unwrap_or_else(|| "provider = local".to_string())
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

/// True only when the file is really named `name` (case-sensitive), never a template copy.
fn is_real_file(path: &Path, name: &str) -> bool {
	let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
		return false;
	};
	let lower = file_name.to_ascii_lowercase();
	!TEMPLATE_SUFFIXES
		.iter()
		.any(|suffix| lower.ends_with(suffix))
		&& file_name == name
}

/// One place a key is looked for, and whether it holds one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPlace {
	/// What the place is, as the doctor names it.
	pub name: String,
	/// Which file or variable answered, when one did.
	pub detail: String,
	/// Whether a key is there.
	pub holds: bool,
}

/// Every place a key is looked for, in the order they are read, and the one that decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyProbe {
	pub places: Vec<KeyPlace>,
	/// Which place wins, as an index into `places`.
	pub chosen: Option<usize>,
	/// Why the model on this machine was asked for over a key, when it was.
	pub forced_local: Option<String>,
}

/// Look in every place a key is read from, without assembling a configuration. What this says
/// is what `load` would do with the same files.
pub fn probe() -> KeyProbe {
	let cwd = env::current_dir()
		.ok()
		.and_then(|dir| dir.canonicalize_plain().ok());
	let dirs: Vec<PathBuf> = cwd
		.as_deref()
		.map(|cwd| search_dirs(cwd).collect())
		.unwrap_or_default();
	let show = |path: &Path| match &cwd {
		Some(cwd) => display_path(path, cwd),
		None => path.display().to_string(),
	};
	let project = dirs
		.iter()
		.find_map(|dir| file_in(dir, ENV_FILE_NAME))
		.and_then(|path| read_table(path).ok())
		.map(|(path, table)| (show(&path), table));
	let user = user_config_path()
		.and_then(|path| read_table(path).ok())
		.map(|(path, table)| (show(&path), table));
	// What the probe says about a place is what is there instead of a key, so the walk's files
	// are read without asking what came out of them.
	let files: Vec<EnvFile> = dirs
		.iter()
		.flat_map(|dir| VARIABLE_FILES.iter().filter_map(|name| file_in(dir, name)))
		.filter_map(|path| {
			read_vars(&path).ok().map(|vars| EnvFile {
				label: show(&path),
				vars,
			})
		})
		.collect();
	let config_dir = user_config_dir()
		.map(|dir| dir.display().to_string())
		.unwrap_or_else(|| "<no configuration directory>".to_string());
	probe_in(
		project
			.as_ref()
			.map(|(label, table)| (label.as_str(), table)),
		user.as_ref().map(|(label, table)| (label.as_str(), table)),
		&files,
		&Exported,
		config_dir,
	)
}

/// The places, from what was found: the same order and the same reading [`assemble`] uses.
fn probe_in(
	project: Option<(&str, &toml::Table)>,
	user: Option<(&str, &toml::Table)>,
	files: &[EnvFile],
	exported: &dyn Vars,
	config_dir: String,
) -> KeyProbe {
	let in_a_file = |found: Option<(&str, &toml::Table)>| {
		// The probe only names where a key stands; it never says which file is whose.
		found.and_then(|(label, table)| from_file(label, table, false))
	};

	let refinery = REFINERY.find(exported, files);
	let project_key = in_a_file(project);
	let file_key = in_the_project_s_env_files(files, exported);
	let user_key = in_a_file(user);
	let exported_key = ambient().find_map(|family| family.exported(exported));

	let places = vec![
		place(
			"REFINERY_API_KEY in the environment, then in an env file",
			refinery.as_ref(),
			files
				.iter()
				.find(|file| file.vars.contains_key("REFINERY_API_KEY"))
				.map_or_else(refinery_is_not_set(files), |file| {
					format!("{} holds an empty one", file.label)
				}),
		),
		place(
			".env.toml in this directory or its parents",
			project_key.as_ref(),
			"no .env.toml here".to_string(),
		),
		place(
			"OPENAI_API_KEY, ANTHROPIC_API_KEY or a provider's own key, in the project's env files",
			file_key.as_ref(),
			if files.is_empty() {
				"no env file here".to_string()
			} else {
				"none of the env files here holds one".to_string()
			},
		),
		place(
			"config.toml in your configuration directory, or ~/.env.toml",
			user_key.as_ref(),
			format!("no config.toml in {config_dir}"),
		),
		place(
			"OPENAI_API_KEY, ANTHROPIC_API_KEY or a provider's own key, exported",
			exported_key.as_ref(),
			"not exported".to_string(),
		),
	];

	let asked_local = |vars: &dyn Vars| {
		vars.get("REFINERY_PROVIDER")
			.is_some_and(|value| value.trim().eq_ignore_ascii_case("local"))
	};
	// A file asks for the model on this machine in either of the two ways the loader reads:
	// `provider = "local"`, which it deserializes, or a `REFINERY_PROVIDER` of its own.
	let file_asks_local = |table: &toml::Table| {
		let named = table.get("provider").is_some_and(|value| {
			value
				.clone()
				.try_into::<Provider>()
				.is_ok_and(|provider| provider == Provider::Local)
		});
		named || asked_local(&Some(table))
	};
	let forced = project.is_some_and(|(_, table)| file_asks_local(table))
		|| user.is_some_and(|(_, table)| file_asks_local(table))
		|| asked_local(exported)
		|| files.iter().any(|file| asked_local(&file.vars));
	let forced_local = forced.then(|| local_was_asked_in(project, user, exported, files));
	let chosen = if forced_local.is_some() {
		None
	} else {
		places.iter().position(|place| place.holds)
	};
	KeyProbe {
		places,
		chosen,
		forced_local,
	}
}

/// What the first place says when it holds nothing: whether any env file is here at all.
fn refinery_is_not_set(files: &[EnvFile]) -> impl Fn() -> String + '_ {
	move || {
		if files.is_empty() {
			"not set".to_string()
		} else {
			"not set, and no env file here holds one".to_string()
		}
	}
}

/// One place, from the credential that was found there or from what is there instead.
fn place(name: &str, found: Option<&Credential>, missed: String) -> KeyPlace {
	KeyPlace {
		name: name.to_string(),
		detail: found.map_or(missed, |credential| credential.source.clone()),
		holds: found.is_some(),
	}
}

/// `dir/name` only when it is a regular file (including through a symlink) and not a template.
fn file_in(dir: &Path, name: &str) -> Option<PathBuf> {
	let candidate = dir.join(name);
	if !candidate.is_file() {
		return None;
	}
	// A symlink with a real-looking name must not silently resolve to a template file.
	let resolved = fs::canonicalize(&candidate).ok()?;
	is_real_file(&resolved, name).then_some(candidate)
}
