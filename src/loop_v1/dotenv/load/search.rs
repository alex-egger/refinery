//! Where the configuration is looked for: the current directory and its parents, and the user's
//! own config and data directories.

use std::{
	env,
	path::{Path, PathBuf},
};

use super::{ENV_FILE_NAME, MAX_ANCESTOR_DEPTH, file_in};
/// The current directory and its parents, for at most [`MAX_ANCESTOR_DEPTH`] steps and never
/// above the home directory: the files there belong to the user, not to a project.
pub(super) fn search_dirs(cwd: &Path) -> impl Iterator<Item = PathBuf> + '_ {
	let home = env::home_dir();
	cwd.ancestors()
		.take_while(move |dir| home.as_deref() != Some(*dir))
		.take(MAX_ANCESTOR_DEPTH)
		.map(Path::to_path_buf)
}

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

/// A path as a person would type it: `./` inside the current directory, `~/` inside the home.
pub(super) fn display_path(path: &Path, cwd: &Path) -> String {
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
