//! Reading the files that were found: a config file's table, and the `KEY=value` lines of a
//! `.env` file.

use std::{
	collections::HashMap,
	fs,
	path::{Path, PathBuf},
};

use crate::Result;
use crate::error::Context as _;

use super::super::config::normalize_table;
pub(super) fn read_table(path: PathBuf) -> Result<(PathBuf, toml::Table)> {
	let text = read_text(&path)?;
	let table =
		toml::from_str(&text).context(format!("invalid config at '{}'", path.display()))?;
	Ok((path, normalize_table(table)))
}

pub(super) fn read_dotenv(path: &Path) -> Result<HashMap<String, String>> {
	Ok(parse_dotenv(&read_text(path)?))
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
