//! Reading the files that were found: a config file's table, and the variables an env file
//! holds, in each of the formats its name can ask for.

use std::{
	collections::HashMap,
	fs,
	path::{Path, PathBuf},
};

use crate::Result;
use crate::error::Context as _;

use super::super::config::normalize_table;

#[cfg(test)]
mod tests;
pub(super) fn read_table(path: PathBuf) -> Result<(PathBuf, toml::Table)> {
	let text = read_text(&path)?;
	let table =
		toml::from_str(&text).context(format!("invalid config at '{}'", path.display()))?;
	Ok((path, normalize_table(table)))
}

/// The variables one env file holds, read in the format its name asks for: `KEY=value` lines
/// unless the name ends in `.toml`, `.json`, `.yaml` or `.yml`. A file that is not valid in its
/// format is an error naming the file: it is somebody's, and half of one read as whole would
/// look like a variable that is missing.
pub(super) fn read_vars(path: &Path) -> Result<HashMap<String, String>> {
	let text = read_text(path)?;
	let name = path
		.file_name()
		.and_then(|name| name.to_str())
		.unwrap_or_default()
		.to_ascii_lowercase();
	let parsed = if name.ends_with(".toml") {
		parse_toml_vars(&text)
	} else if name.ends_with(".json") {
		parse_json_vars(&text)
	} else if name.ends_with(".yaml") || name.ends_with(".yml") {
		super::yaml::parse_yaml(&text)
	} else {
		Ok(parse_dotenv(&text))
	};
	parsed
		.map_err(|reason| format!("invalid env file at '{}': {reason}", path.display()).into())
}

/// Whether `name` is a variable's: letters, digits and underscores, and nothing else. A key of
/// another shape in a structured file (`my key`, `a.b`) is somebody's setting, not a variable.
pub(super) fn is_variable_name(name: &str) -> bool {
	!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The variables in a TOML env file (`env.toml`): every string at the top level, and every
/// string in an `[env]` or `[environment]` table over them. A number, a boolean or a table is
/// not a variable: in TOML a value is a string when it is quoted.
pub(super) fn parse_toml_vars(text: &str) -> Result<HashMap<String, String>, String> {
	let table: toml::Table = toml::from_str(text).map_err(|error| error.to_string())?;
	let mut vars = HashMap::new();
	for section in ["env", "environment"] {
		if let Some(toml::Value::Table(under)) = table.get(section) {
			take_strings(
				&mut vars,
				under
					.iter()
					.map(|(name, value)| (name.as_str(), value.as_str())),
			);
		}
	}
	take_strings(
		&mut vars,
		table
			.iter()
			.map(|(name, value)| (name.as_str(), value.as_str())),
	);
	Ok(vars)
}

/// The variables in a JSON env file (`.env.json`): the strings of the top-level object, and
/// those of an object under `env` or `environment` over them. An object of any other shape is
/// not an env file.
pub(super) fn parse_json_vars(text: &str) -> Result<HashMap<String, String>, String> {
	let value: serde_json::Value =
		serde_json::from_str(text).map_err(|error| error.to_string())?;
	let Some(object) = value.as_object() else {
		return Err("it is not an object of names to values".to_string());
	};
	let mut vars = HashMap::new();
	for section in ["env", "environment"] {
		if let Some(serde_json::Value::Object(under)) = object.get(section) {
			take_strings(&mut vars, json_strings(under));
		}
	}
	take_strings(&mut vars, json_strings(object));
	Ok(vars)
}

/// The strings of a JSON object, each with its name.
fn json_strings(
	under: &serde_json::Map<String, serde_json::Value>,
) -> impl Iterator<Item = (&str, Option<&str>)> {
	under
		.iter()
		.map(|(name, value)| (name.as_str(), value.as_str()))
}

/// Put the pairs that are a variable's name and a string into `vars`; the first value for a
/// name is the one kept.
fn take_strings<'a>(
	vars: &mut HashMap<String, String>,
	pairs: impl Iterator<Item = (&'a str, Option<&'a str>)>,
) {
	for (name, value) in pairs {
		if let Some(value) = value
			&& is_variable_name(name)
		{
			vars.entry(name.to_string())
				.or_insert_with(|| value.to_string());
		}
	}
}

fn read_text(path: &Path) -> Result<String> {
	let raw =
		fs::read_to_string(path).context(format!("failed to read '{}'", path.display()))?;
	// Notepad leaves a byte-order mark at the top of the file.
	Ok(raw.trim_start_matches('\u{feff}').to_string())
}

/// `KEY=value` lines, the way other dotenv loaders read them: blank lines and `#` comments are
/// skipped, `export` is allowed, quotes are dropped, and an unquoted value ends at a ` #`.
/// A line that is none of those is skipped rather than failing the startup.
pub(super) fn parse_dotenv(text: &str) -> HashMap<String, String> {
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
		if !is_variable_name(key) {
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
