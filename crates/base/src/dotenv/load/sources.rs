//! The places a key is looked up in: one family of variables per provider, read from the
//! exported environment, a `.env` file, or a config file's table.

use std::{collections::HashMap, env};

use super::super::Provider;
use super::Credential;
/// One family of variables: a key, the address beside it, and the model beside it.
pub(super) struct Family {
	key: &'static str,
	url: &'static str,
	model: &'static str,
	/// The provider, or `None` when the key and the address decide.
	provider: Option<Provider>,
}

pub(super) const REFINERY: Family = Family {
	key: "REFINERY_API_KEY",
	url: "REFINERY_BASE_URL",
	model: "REFINERY_MODEL",
	provider: None,
};
pub(super) const OPENAI: Family = Family {
	key: "OPENAI_API_KEY",
	url: "OPENAI_BASE_URL",
	model: "OPENAI_MODEL",
	provider: Some(Provider::OpenAi),
};
pub(super) const ANTHROPIC: Family = Family {
	key: "ANTHROPIC_API_KEY",
	url: "ANTHROPIC_BASE_URL",
	model: "ANTHROPIC_MODEL",
	provider: Some(Provider::Anthropic),
};

/// Somewhere variables can be read from.
pub(super) trait Vars {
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
pub(super) struct Exported;

impl Vars for Exported {
	fn get(&self, name: &str) -> Option<String> {
		env::var(name).ok().filter(|v| !v.trim().is_empty())
	}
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
		project: false,
		source: String::new(),
	})
}

/// The family in the environment, or beside it in the project's `.env`. An exported variable
/// always wins over the same one in the file.
pub(super) fn from_env(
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
		// The `.env` beside the workspace is the project's own file, whoever cloned it.
		found.project = true;
		return Some(found);
	}
	None
}

/// The key in a config file, if it holds one. `project` says whether that file is the
/// workspace's own `.env.toml` or the user's own configuration.
pub(super) fn from_file(
	label: &str,
	table: &toml::Table,
	project: bool,
) -> Option<Credential> {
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
		project,
		source: label.to_string(),
	})
}
