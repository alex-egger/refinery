//! Tests for the families: that the table says what rig says, that each provider's model is one
//! rig's catalog still lists, and that a family's key, address and model travel together.

use rig::catalog::Catalog;
use rig::providers::openai::wire as dialects;
use rig::providers::registry::{Format, ProviderId};
use rig::providers::xai::DIALECT as XAI;

use super::*;

fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
	pairs
		.iter()
		.map(|(k, v)| (k.to_string(), v.to_string()))
		.collect()
}

fn env_file(label: &str, pairs: &[(&str, &str)]) -> EnvFile {
	EnvFile {
		label: label.to_string(),
		vars: vars(pairs),
	}
}

fn family(key: &str) -> &'static Family {
	ambient()
		.chain(std::iter::once(&REFINERY))
		.find(|family| family.key == key)
		.unwrap_or_else(|| panic!("no family reads `{key}`"))
}

#[test]
fn every_provider_s_family_is_what_its_dialect_says() {
	let mut keys = Vec::new();
	for family in PROVIDERS {
		let dialect = family.dialect.expect("a provider's family has a dialect");
		assert_eq!(family.key, dialect.api_key_env, "{}", dialect.name);
		// The address variable is rig's where rig names one, and never another name beside it.
		assert_eq!(
			dialect.base_url_env.unwrap_or(family.url),
			family.url,
			"{}",
			dialect.name
		);
		// The model's is the key's own, with `MODEL` where `KEY` was.
		assert_eq!(
			family.model,
			format!("{}_MODEL", family.key.strip_suffix("_API_KEY").unwrap()),
			"{}",
			dialect.name
		);
		assert_eq!(
			family.provider,
			Some(Provider::Compatible),
			"{}",
			dialect.name
		);
		// The dialect's address is what a key without one is used on, so nothing may make it
		// depend on the key itself.
		assert!(
			dialect
				.quirks
				.hooks
				.is_none_or(|hooks| hooks.default_endpoint.is_none()),
			"{}",
			dialect.name
		);
		// A provider that cannot take a tool call cannot run a session, and one that is not
		// hosted is not picked up from a shell.
		assert!(dialect.quirks.supports_tools, "{}", dialect.name);
		assert!(dialect.base_url.starts_with("https://"), "{}", dialect.name);
		keys.push(family.key);
	}
	// No two families read the same variable.
	keys.extend([REFINERY.key, OPENAI.key, ANTHROPIC.key]);
	let mut unique = keys.clone();
	unique.sort_unstable();
	unique.dedup();
	assert_eq!(keys.len(), unique.len(), "{keys:?}");
	// xAI's dialect lives beside its provider and not in the table the rest are in, which is
	// where it was read off first: it is still one of rig's.
	assert!(dialects::all().any(|dialect| dialect == &XAI));
}

/// The names a shell can set, in the order they are read after OpenAI's and Anthropic's. They
/// are what the documentation promises, so a change here is one there.
const DOCUMENTED: [(&str, &str, &str, &str); 9] = [
	(
		"OPENROUTER_API_KEY",
		"OPENROUTER_BASE_URL",
		"OPENROUTER_MODEL",
		"",
	),
	(
		"DEEPSEEK_API_KEY",
		"DEEPSEEK_BASE_URL",
		"DEEPSEEK_MODEL",
		"deepseek-flash",
	),
	(
		"GROQ_API_KEY",
		"GROQ_BASE_URL",
		"GROQ_MODEL",
		"openai/gpt-oss-120b",
	),
	(
		"MINIMAX_API_KEY",
		"MINIMAX_API_BASE",
		"MINIMAX_MODEL",
		"MiniMax-M3.1-Flash",
	),
	(
		"MISTRAL_API_KEY",
		"MISTRAL_BASE_URL",
		"MISTRAL_MODEL",
		"mistral-small-2603",
	),
	(
		"MOONSHOT_API_KEY",
		"MOONSHOT_API_BASE",
		"MOONSHOT_MODEL",
		"kimi-k2.6",
	),
	(
		"TOGETHER_API_KEY",
		"TOGETHER_BASE_URL",
		"TOGETHER_MODEL",
		"zai-org/GLM-5.3-Flash",
	),
	("XAI_API_KEY", "XAI_BASE_URL", "XAI_MODEL", "grok-4.3"),
	("ZAI_API_KEY", "ZAI_API_BASE", "ZAI_MODEL", "glm-5.3-flash"),
];

#[test]
fn the_table_is_the_documented_one() {
	assert_eq!(PROVIDERS.len(), DOCUMENTED.len());
	for (family, (key, url, model, default_model)) in PROVIDERS.iter().zip(DOCUMENTED) {
		assert_eq!(family.key, key);
		assert_eq!(family.url, url);
		assert_eq!(family.model, model);
		assert_eq!(
			family.default_model,
			Some(default_model).filter(|m| !m.is_empty())
		);
	}
	assert_eq!(
		(REFINERY.key, REFINERY.url, REFINERY.model),
		("REFINERY_API_KEY", "REFINERY_BASE_URL", "REFINERY_MODEL")
	);
	assert_eq!(
		(OPENAI.key, OPENAI.url, OPENAI.model),
		("OPENAI_API_KEY", "OPENAI_BASE_URL", "OPENAI_MODEL")
	);
	assert_eq!(
		(ANTHROPIC.key, ANTHROPIC.url, ANTHROPIC.model),
		("ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "ANTHROPIC_MODEL")
	);
}

#[test]
fn every_provider_s_model_is_one_rig_s_catalog_still_lists() {
	let catalog = Catalog::builtin();
	for family in PROVIDERS {
		// OpenRouter comes to the `kimi` preset, which is not its model to name.
		let Some(model) = family.default_model else {
			assert_eq!(family.key, "OPENROUTER_API_KEY");
			continue;
		};
		let dialect = family.dialect.unwrap();
		let provider = ProviderId::new(dialect.name, Format::OpenAi)
			.unwrap_or_else(|| panic!("{} is not in the catalog", dialect.name));
		let listed = catalog
			.get_exact(provider, model)
			.unwrap_or_else(|| panic!("{} lists no `{model}`", dialect.name));
		assert!(listed.tools, "{model}");
		assert!(!listed.deprecated, "{model}");
	}
}

#[test]
fn the_ambient_families_are_read_openai_then_anthropic_then_the_table_s() {
	let keys: Vec<&str> = ambient().map(|family| family.key).collect();
	assert_eq!(
		&keys[..3],
		["OPENAI_API_KEY", "ANTHROPIC_API_KEY", "OPENROUTER_API_KEY"]
	);
	assert_eq!(keys.len(), 2 + PROVIDERS.len());
	assert!(!keys.contains(&"REFINERY_API_KEY"));
}

#[test]
fn an_exported_value_is_read_without_the_whitespace_around_it() {
	assert_eq!(
		exported_value(" sk-1\r\n".to_string()).as_deref(),
		Some("sk-1")
	);
	assert_eq!(
		exported_value("\tsk-1\t".to_string()).as_deref(),
		Some("sk-1")
	);
	// What is inside is the value's own.
	assert_eq!(exported_value(" a b ".to_string()).as_deref(), Some("a b"));
	assert_eq!(
		exported_value("  a # b  ".to_string()).as_deref(),
		Some("a # b")
	);
	assert_eq!(exported_value("   ".to_string()), None);
	assert_eq!(exported_value("\r\n".to_string()), None);
	assert_eq!(exported_value(String::new()), None);
}

#[test]
fn a_family_takes_its_key_address_and_model_from_the_place_that_holds_the_key() {
	let groq = family("GROQ_API_KEY");
	let shell = vars(&[
		("GROQ_API_KEY", "k"),
		("GROQ_BASE_URL", "https://shell.test/v1"),
		("GROQ_MODEL", "m"),
	]);
	let found = groq.exported(&shell).unwrap();
	assert_eq!(found.source, "GROQ_API_KEY");
	assert_eq!(found.base_url, "https://shell.test/v1");
	assert_eq!(found.model, Some(ModelSpec::Custom("m".to_string())));
	assert_eq!(found.default_model, groq.default_model);
	assert_eq!(found.dialect, groq.dialect);
	assert!(!found.project && !found.from_file);

	// The first file that holds the key, and no other.
	let files = [
		env_file("./.env", &[("GROQ_BASE_URL", "https://near.test/v1")]),
		env_file("../env.toml", &[("GROQ_API_KEY", "k")]),
		env_file("../../.env", &[("GROQ_API_KEY", "farther")]),
	];
	let found = groq.in_files(&files).unwrap();
	assert_eq!(found.api_key, "k");
	assert_eq!(found.source, "GROQ_API_KEY in ../env.toml");
	assert!(found.project);
	// The address is the provider's own: the nearer file's is not borrowed.
	assert_eq!(found.base_url, dialects::GROQ.base_url);

	// Exported wins over a file for the same family, and a file holds no family without its
	// key, whatever else it holds.
	assert_eq!(groq.find(&shell, &files).unwrap().source, "GROQ_API_KEY");
	assert!(groq.find(&HashMap::new(), &files[..1]).is_none());
	assert!(groq.in_files(&[]).is_none());
}

#[test]
fn refinery_s_key_says_its_provider_by_its_shape_unless_an_address_does() {
	let refinery = family("REFINERY_API_KEY");
	let openai = refinery
		.exported(&vars(&[("REFINERY_API_KEY", "sk-openai")]))
		.unwrap();
	assert_eq!(openai.provider, Provider::OpenAi);
	assert_eq!(openai.base_url, "");
	assert_eq!(openai.dialect, None);
	let anthropic = refinery
		.exported(&vars(&[("REFINERY_API_KEY", "sk-ant-0")]))
		.unwrap();
	assert_eq!(anthropic.provider, Provider::Anthropic);
	let compatible = refinery
		.exported(&vars(&[
			("REFINERY_API_KEY", "sk-ant-0"),
			("REFINERY_BASE_URL", "https://gateway.test/v1"),
		]))
		.unwrap();
	assert_eq!(compatible.provider, Provider::Compatible);
	assert_eq!(compatible.base_url, "https://gateway.test/v1");
	assert_eq!(compatible.model, None);
	assert!(
		refinery
			.exported(&vars(&[("REFINERY_BASE_URL", "https://x.test")]))
			.is_none()
	);
}
