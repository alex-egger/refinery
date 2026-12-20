//! Saving an API key into the user's own configuration file.
//!
//! The file is edited where it already says what the key is, and a line is added where it does
//! not, so comments and every other setting survive. Nothing replaces the file until the text
//! that would result reads back as the key it is meant to hold, and the replacement is one
//! rename, so a failure leaves what was there whole. The key itself is never printed.

use std::{
	fs,
	io::Write,
	path::{Path, PathBuf},
};

use super::Provider;
use super::load::user_config_dir;
use crate::Error;
use crate::error::Context as _;

/// What was saved, without the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
	/// The file the key is in.
	pub path: PathBuf,
	/// The API the loader will read the key as: `openai`, `anthropic` or `compatible`.
	pub provider: String,
	/// Whether a `provider = "local"` line was taken out, which would have kept the key unused.
	pub dropped_local: bool,
}

/// Save `api_key` in `config.toml` in the user's configuration directory.
pub fn save_api_key(
	api_key: &str,
	base_url: Option<&str>,
	provider: Option<&str>,
) -> Result<Saved, Error> {
	let dir = user_config_dir().ok_or_else(|| {
		"no configuration directory on this machine: put the key in the environment instead"
			.to_string()
	})?;
	save_in(&dir.join("config.toml"), api_key, base_url, provider)
}

/// Save `api_key` in the file at `path`, keeping everything else the file says.
pub fn save_in(
	path: &Path,
	api_key: &str,
	base_url: Option<&str>,
	provider: Option<&str>,
) -> Result<Saved, Error> {
	let key = api_key.trim();
	if key.is_empty() {
		return Err("no key was given".into());
	}
	if key.chars().any(char::is_control) {
		return Err(
			"that is not a key: it holds a control character, so nothing was written".into(),
		);
	}
	let url = match base_url.map(str::trim).filter(|url| !url.is_empty()) {
		Some(url) if url.starts_with("http://") || url.starts_with("https://") => Some(url),
		Some(url) => {
			return Err(format!(
				"`{url}` is not an address: it starts with http:// or https://"
			)
			.into());
		}
		None => None,
	};
	let named = provider.map(named_provider).transpose()?;
	if named == Some(Provider::Compatible) && url.is_none() {
		return Err(
			"an endpoint that speaks the OpenAI API needs its address too: pass one".into(),
		);
	}

	let before = match fs::read_to_string(path) {
		Ok(text) => text,
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
		Err(e) => return Err(format!("could not read {}: {e}", path.display()).into()),
	};
	// A file that is not valid TOML is left exactly as it is: it is somebody's, and a key
	// written beside a syntax error would still not be read.
	toml::from_str::<toml::Table>(&before).map_err(|e| {
		format!(
			"{} is not valid TOML, so nothing was written: {e}",
			path.display()
		)
	})?;

	let (after, dropped_local) = edited(&before, key, url, named)?;
	let check: toml::Table = toml::from_str(&after).map_err(|e| {
		format!("the file would not have been valid TOML, so nothing was written: {e}")
	})?;
	reads_back(&check, key)?;
	write_private(path, &after)?;

	Ok(Saved {
		path: path.to_path_buf(),
		provider: canonical(
			named.unwrap_or_else(|| Provider::for_key(key, url.unwrap_or_default())),
		)
		.to_string(),
		dropped_local,
	})
}

/// The provider a name asks for, as a key may be saved for it.
fn named_provider(name: &str) -> Result<Provider, Error> {
	let parsed: Provider = toml::Value::String(name.trim().to_ascii_lowercase())
		.try_into()
		.map_err(|_| {
			format!(
				"`{name}` is not an API a key can be saved for: the ones are openai, anthropic and compatible"
			)
		})?;
	match parsed {
		Provider::Local => Err(
			"the model on this machine needs no key, so a key cannot be saved for it".into(),
		),
		other => Ok(other),
	}
}

/// The name a provider is written under in a file.
fn canonical(provider: Provider) -> &'static str {
	match provider {
		Provider::OpenAi => "openai",
		Provider::Anthropic => "anthropic",
		Provider::Compatible => "compatible",
		Provider::Local => "local",
	}
}

/// `before` with the key in it, and with the address and provider when they are given. Only the
/// lines above the first table are touched: a key written under `[keys]` would be another one.
fn edited(
	before: &str,
	key: &str,
	base_url: Option<&str>,
	provider: Option<Provider>,
) -> Result<(String, bool), Error> {
	let lines: Vec<String> = before.lines().map(str::to_string).collect();
	let split = lines
		.iter()
		.position(|line| line.trim_start().starts_with('['))
		.unwrap_or(lines.len());
	let (mut head, tail) = (lines[..split].to_vec(), lines[split..].to_vec());

	// `provider = "local"` asks for the model on this machine whatever key turns up, so a key
	// saved beside it would never be used. It goes, and the caller is told that it did.
	let mut dropped_local = false;
	head.retain(|line| {
		let local = assigns(line, "provider")
			&& value_of(line).is_some_and(|value| value.eq_ignore_ascii_case("local"));
		dropped_local |= local;
		!local
	});

	set(&mut head, "personal", "api_key", key)?;
	if let Some(url) = base_url {
		set(&mut head, "or_url", "base_url", url)?;
	}
	if let Some(provider) = provider {
		set(&mut head, "provider", "provider", canonical(provider))?;
	}

	head.extend(tail);
	let mut text = head.join("\n");
	text.push('\n');
	Ok((text, dropped_local))
}

/// Put `name` at the top level of `head`: the line that already assigns it, or its `alias`, is
/// replaced where it stands, and a new line is added where none is.
fn set(head: &mut Vec<String>, name: &str, alias: &str, value: &str) -> Result<(), Error> {
	let at = head
		.iter()
		.position(|line| assigns(line, name))
		.or_else(|| head.iter().position(|line| assigns(line, alias)));
	match at {
		Some(at) => {
			let spelled = if assigns(&head[at], name) {
				name
			} else {
				alias
			};
			head[at] = line(spelled, value)?;
		}
		None => head.push(line(name, value)?),
	}
	Ok(())
}

/// Whether `line` assigns the top-level `name`. `personal_extra` is not `personal`.
fn assigns(line: &str, name: &str) -> bool {
	line.trim_start()
		.to_ascii_lowercase()
		.strip_prefix(name)
		.is_some_and(|rest| rest.trim_start().starts_with('='))
}

/// What a line assigns, without its quotes.
fn value_of(line: &str) -> Option<String> {
	let (_, value) = line.split_once('=')?;
	Some(value.trim().trim_matches(['"', '\'']).to_string())
}

/// One `name = value` line, quoted and escaped by the serializer rather than by hand.
fn line(name: &str, value: &str) -> Result<String, Error> {
	let mut table = toml::Table::new();
	table.insert(name.to_string(), toml::Value::String(value.to_string()));
	toml::to_string(&table)
		.map(|text| text.trim_end().to_string())
		.context(format!("could not write {name}"))
}

/// The key must come back out of the text that is about to be written.
fn reads_back(table: &toml::Table, key: &str) -> Result<(), Error> {
	let found = table
		.get("personal")
		.or_else(|| table.get("api_key"))
		.and_then(toml::Value::as_str);
	if found == Some(key) {
		Ok(())
	} else {
		Err("the file would not have read back as the key that was given, so nothing was written"
			.into())
	}
}

/// Replace `path` with `text` in one move, in a file only its owner can read.
fn write_private(path: &Path, text: &str) -> Result<(), Error> {
	let dir = path
		.parent()
		.ok_or_else(|| format!("{} has no directory to live in", path.display()))?;
	fs::create_dir_all(dir).context(format!("could not create {}", dir.display()))?;
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt;
		// The directory is this tool's own, and a key in it is the user's alone.
		let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
	}
	let beside = path.with_extension("toml.new");
	// The key file is private from its first byte, not only after the bytes are in: a crash
	// between writing and a chmod afterwards used to leave it readable by every local user.
	let mut options = fs::OpenOptions::new();
	options.write(true).create_new(true);
	#[cfg(unix)]
	{
		use std::os::unix::fs::OpenOptionsExt;
		options.mode(0o600);
	}
	let mut file = options
		.open(&beside)
		.context(format!("could not write {}", beside.display()))?;
	file.write_all(text.as_bytes())
		.context(format!("could not write {}", beside.display()))?;
	file.sync_all()
		.context(format!("could not write {}", beside.display()))?;
	drop(file);
	fs::rename(&beside, path).context(format!("could not write {}", path.display()))
}

#[cfg(test)]
mod tests;
