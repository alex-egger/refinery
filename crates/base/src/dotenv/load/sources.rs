//! The places a key is looked up in: one family of variables per provider, read from the
//! exported environment or from an env file, and a config file's table.
//!
//! A provider's family is its own: the variable its SDKs read the key from, the address beside
//! it, and the model beside it. For a provider rig knows a dialect for, the key's name and the
//! address used when none is given are read off that dialect, so each is said once, and what
//! changes there changes here.

use std::{collections::HashMap, env};

use rig::providers::openai::wire as dialects;
use rig::providers::openai::wire::Dialect;
use rig::providers::xai::DIALECT as XAI;

use super::super::Provider;
use super::{Credential, EnvFile};
use crate::model_spec::ModelSpec;

/// One family of variables: a key, the address beside it, and the model beside it.
pub(super) struct Family {
	key: &'static str,
	url: &'static str,
	model: &'static str,
	/// The provider, or `None` when the key and the address decide.
	provider: Option<Provider>,
	/// The provider's dialect in rig, when the key is read under the provider's own name.
	dialect: Option<&'static Dialect>,
	/// The model when nothing names one, where the family decides it. `None` leaves it to the
	/// provider.
	default_model: Option<&'static str>,
	/// Whether the presets of [`ModelSpec`] fit this key. They are OpenRouter's IDs.
	presets: bool,
}

pub(super) const REFINERY: Family = Family {
	key: "REFINERY_API_KEY",
	url: "REFINERY_BASE_URL",
	model: "REFINERY_MODEL",
	provider: None,
	dialect: None,
	default_model: None,
	presets: false,
};
pub(super) const OPENAI: Family = Family {
	key: "OPENAI_API_KEY",
	url: "OPENAI_BASE_URL",
	model: "OPENAI_MODEL",
	provider: Some(Provider::OpenAi),
	dialect: None,
	default_model: None,
	presets: false,
};
pub(super) const ANTHROPIC: Family = Family {
	key: "ANTHROPIC_API_KEY",
	url: "ANTHROPIC_BASE_URL",
	model: "ANTHROPIC_MODEL",
	provider: Some(Provider::Anthropic),
	dialect: None,
	default_model: None,
	presets: false,
};

/// A provider rig knows: its key under the name rig reads it by, spoken to as its dialect says,
/// on the model named when nothing names one.
const fn named(
	dialect: &'static Dialect,
	url: &'static str,
	model: &'static str,
	default_model: &'static str,
) -> Family {
	Family {
		key: dialect.api_key_env,
		url,
		model,
		provider: Some(Provider::Compatible),
		dialect: Some(dialect),
		default_model: Some(default_model),
		presets: false,
	}
}

/// The providers whose own key is picked up from the environment or from an env file, after
/// OpenAI's and Anthropic's and in this order. The model each comes to when nothing names one is
/// the cheap tier of its line, as the catalog rig 0.47 baked on 2026-11-23 lists it; a test in
/// `tests` reads each back out of that catalog, so a model retired from it fails there.
const PROVIDERS: [Family; 9] = [
	// The presets are this provider's IDs, and any compatible endpoint comes to the `kimi` one.
	Family {
		default_model: None,
		presets: true,
		..named(
			&dialects::OPENROUTER,
			"OPENROUTER_BASE_URL",
			"OPENROUTER_MODEL",
			"",
		)
	},
	named(
		&dialects::DEEPSEEK,
		"DEEPSEEK_BASE_URL",
		"DEEPSEEK_MODEL",
		"deepseek-flash",
	),
	named(
		&dialects::GROQ,
		"GROQ_BASE_URL",
		"GROQ_MODEL",
		"openai/gpt-oss-120b",
	),
	named(
		&dialects::MINIMAX,
		"MINIMAX_API_BASE",
		"MINIMAX_MODEL",
		"MiniMax-M3.1-Flash",
	),
	named(
		&dialects::MISTRAL,
		"MISTRAL_BASE_URL",
		"MISTRAL_MODEL",
		"mistral-small-2603",
	),
	named(
		&dialects::MOONSHOT,
		"MOONSHOT_API_BASE",
		"MOONSHOT_MODEL",
		"kimi-k2.6",
	),
	named(
		&dialects::TOGETHER,
		"TOGETHER_BASE_URL",
		"TOGETHER_MODEL",
		"zai-org/GLM-5.3-Flash",
	),
	named(&XAI, "XAI_BASE_URL", "XAI_MODEL", "grok-4.3"),
	named(&dialects::ZAI, "ZAI_API_BASE", "ZAI_MODEL", "glm-5.3-flash"),
];

/// The families read after `REFINERY`'s, in the order they are read: OpenAI's, Anthropic's, then
/// the providers'.
pub(super) fn ambient() -> impl Iterator<Item = &'static Family> {
	[&OPENAI, &ANTHROPIC].into_iter().chain(PROVIDERS.iter())
}

impl Family {
	/// The family in one place, when the place holds its key. Whatever is missing there stays
	/// missing: nothing is borrowed from another place, so a key is never sent to an address
	/// that some other file chose. The one thing a place cannot say is the provider's own
	/// address, which the dialect holds.
	fn take(&self, vars: &dyn Vars) -> Option<Credential> {
		let api_key = vars.get(self.key)?;
		let base_url = vars.get(self.url).unwrap_or_else(|| {
			self.dialect
				.map_or(String::new(), |dialect| dialect.base_url.to_string())
		});
		Some(Credential {
			provider: self
				.provider
				.unwrap_or_else(|| Provider::for_key(&api_key, &base_url)),
			api_key,
			base_url,
			model: vars.get(self.model).map(ModelSpec::Custom),
			default_model: self.default_model,
			presets: self.presets,
			from_file: false,
			project: false,
			source: String::new(),
			dialect: self.dialect,
		})
	}

	/// The family in the exported environment.
	pub(super) fn exported(&self, exported: &dyn Vars) -> Option<Credential> {
		let mut found = self.take(exported)?;
		found.source = self.key.to_string();
		Some(found)
	}

	/// The family in one env file, when the file holds its key. An env file beside the
	/// workspace is the project's own, whoever cloned it.
	pub(super) fn in_file(&self, file: &EnvFile) -> Option<Credential> {
		let mut found = self.take(&file.vars)?;
		found.source = format!("{} in {}", self.key, file.label);
		found.project = true;
		Some(found)
	}

	/// The family in the first env file, nearest first, that holds its key.
	pub(super) fn in_files(&self, files: &[EnvFile]) -> Option<Credential> {
		files.iter().find_map(|file| self.in_file(file))
	}

	/// The family in the exported environment, or beside it in the first env file that holds
	/// its key. An exported variable always wins over the same one in a file.
	pub(super) fn find(&self, exported: &dyn Vars, files: &[EnvFile]) -> Option<Credential> {
		self.exported(exported).or_else(|| self.in_files(files))
	}
}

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
		env::var(name).ok().and_then(exported_value)
	}
}

/// An exported value as a file's would be read: without the whitespace around it, and
/// nothing at all when that is all there is. A key pasted into a shell with a space or a
/// carriage return after it is still that key.
pub(super) fn exported_value(value: String) -> Option<String> {
	let value = value.trim().to_string();
	(!value.is_empty()).then_some(value)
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
		default_model: None,
		// A file's key keeps the file's model, presets included.
		presets: true,
		from_file: true,
		project,
		source: label.to_string(),
		dialect: None,
	})
}

#[cfg(test)]
mod tests;
