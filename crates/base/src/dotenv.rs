//! Configuration: the provider credentials, the model, and session defaults.
//!
//! [`Env::new`] assembles an [`Env`] from several places. Settings such as `[budget]` or
//! `[swarm]` layer: the user's config file first, then the project's `.env.toml` on top of it.
//! The key is different, since only one can be used: the first place that holds one decides the
//! provider. The order is listed in the `load` module. Where no key turns up at all, the model on
//! this machine is used.
//!
//! Committed templates such as `.env.toml.example` are never discovered or read.
//!
//! The parts: config holds the typed configuration, load the assembling of it.

use std::path::PathBuf;

mod config;
mod load;
mod save;

pub use config::{CompletionRoute, Env, Keys, Provider};
pub use load::{KeyPlace, KeyProbe, key_lookup_message, probe};
pub use save::{Saved, save_api_key, save_in};

/// The names an env file is read under in a directory, in the order they are read there.
/// The workspace confinement keeps each of them from the model's tools.
pub fn env_file_names() -> &'static [&'static str] {
	&load::VARIABLE_FILES
}

/// Where this OS keeps the user's refinery configuration: `%APPDATA%\refinery`,
/// `~/Library/Application Support/refinery`, or `$XDG_CONFIG_HOME/refinery`.
pub fn user_config_dir() -> Option<PathBuf> {
	load::user_config_dir()
}

/// Where this OS keeps the user's refinery data: `%LOCALAPPDATA%\refinery`,
/// `~/Library/Application Support/refinery`, or `$XDG_DATA_HOME/refinery`.
pub fn user_data_dir() -> Option<PathBuf> {
	load::user_data_dir()
}
