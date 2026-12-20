//! Where the configuration is looked for: the current directory and its parents, and the user's
//! own config and data directories.

#[cfg(unix)]
use std::fs;
use std::{
	env,
	path::{Path, PathBuf},
};

use super::{ENV_FILE_NAME, MAX_ANCESTOR_DEPTH, file_in};

/// The files a directory's variables are read from, in the order they are read: the first one
/// that holds a variable is where the variable is read from.
///
/// A name with a dot in front is what a `.gitignore` leaves out (this repository's own does), so
/// it is the user's own more often than not; one without is more often committed for everybody.
/// The user's own stand first, and `.env.local`, the overrides, before `.env`.
///
/// `.env.toml` is not among them: it is the project's settings file, read once and whole.
pub(in crate::dotenv) const VARIABLE_FILES: [&str; 9] = [
	".env.local",
	".env.yaml",
	".env.yml",
	".env.json",
	"env.toml",
	"env.yaml",
	"env.yml",
	"env.json",
	".env",
];

/// The current directory and its parents, for at most [`MAX_ANCESTOR_DEPTH`] steps, never at or
/// above the home directory and never inside a directory everyone with an account can write to:
/// the files there belong to the user and not to a project, and in one that is everybody's a
/// file is anybody's.
pub(super) fn search_dirs(cwd: &Path) -> impl Iterator<Item = PathBuf> + '_ {
	let home = env::home_dir();
	cwd.ancestors()
		.take_while(move |dir| home.as_deref() != Some(*dir) && !everybody_s(dir))
		.take(MAX_ANCESTOR_DEPTH)
		.map(Path::to_path_buf)
}

/// Whether everyone with an account here can write in `dir`, so that a file in it is anybody's.
/// Windows keeps no such bit in a file's mode, and there the walk goes on.
///
/// Both versions are compiled everywhere, so the one this machine does not run is checked here.
#[cfg(unix)]
fn everybody_s_unix(dir: &Path) -> bool {
	use std::os::unix::fs::PermissionsExt;
	fs::metadata(dir).is_ok_and(|meta| meta.permissions().mode() & 0o002 != 0)
}

#[allow(dead_code)]
fn everybody_s_other(_dir: &Path) -> bool {
	false
}

#[cfg(not(unix))]
use self::everybody_s_other as everybody_s;
#[cfg(unix)]
use self::everybody_s_unix as everybody_s;

/// The user's config file: `config.toml` in refinery's config directory, or the older `~/.env.toml`.
pub(super) fn user_config_path() -> Option<PathBuf> {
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

/// A path as a person would type it: `./` inside the current directory, `../` the way up to
/// one above it, `~/` inside the home.
pub(super) fn display_path(path: &Path, cwd: &Path) -> String {
	if let Ok(relative) = path.strip_prefix(cwd) {
		return format!("./{}", relative.display());
	}
	// A file in a directory above the current one: the way up to it, as `cd ..` spells it.
	if let Some(dir) = path.parent()
		&& let Ok(below) = cwd.strip_prefix(dir)
	{
		return format!(
			"{}{}",
			"../".repeat(below.components().count()),
			path.file_name()
				.map_or(String::new(), |name| name.to_string_lossy().into_owned())
		);
	}
	if let Some(home) = env::home_dir()
		&& let Ok(relative) = path.strip_prefix(home)
	{
		return format!("~/{}", relative.display());
	}
	path.display().to_string()
}

/// Where an API key can be put, for a session that cannot use the model on this machine.
pub fn key_lookup_message() -> String {
	let config_dir = user_config_dir()
		.map(|dir| dir.display().to_string())
		.unwrap_or_else(|| "<config directory>".to_string());
	format!(
		"an API key goes in one of these places, and the first one that holds one is used:\n  \
		REFINERY_API_KEY             in the environment, then in an env file\n  \
		.env.toml                    in this directory or its parents\n  \
		OPENAI_API_KEY               in an env file in this project; ANTHROPIC_API_KEY and a \
		provider's own key (GROQ_API_KEY, OPENROUTER_API_KEY, ...) are read the same way\n  \
		config.toml or ~/.env.toml   in {config_dir}, then in the home directory\n  \
		OPENAI_API_KEY               in the environment, then ANTHROPIC_API_KEY, then a provider's \
		own key\n\n\
		An env file is any of .env, .env.local, env.toml, .env.yaml, .env.yml, .env.json and the \
		same three without the dot, in this directory or its parents. \
		The quickest way in is `export OPENAI_API_KEY=...` or `export ANTHROPIC_API_KEY=...`. \
		For a specific endpoint, copy .env.toml.example to .env.toml and fill it in."
	)
}
