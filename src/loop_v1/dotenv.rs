//! Configuration: the provider credentials, the model, and session defaults.
//!
//! [`Env::new`] assembles an [`Env`] from several places. Settings such as `[budget]` or
//! `[swarm]` layer: the user's config file first, then the project's `.env.toml` on top of it.
//! The key is different, since only one can be used: the first place that holds one decides the
//! provider. The order is listed in the `load` module. Where no key turns up at all, the model on
//! this machine is used ([`crate::loop_v1::local`]).
//!
//! Committed templates such as `.env.toml.example` are never discovered or read.

use std::{
	fmt, fs,
	path::{Path, PathBuf},
};

use serde::Deserialize;

use crate::{
	Result,
	loop_v1::{
		agent::prune::{CompactionConfig, CompactionMode},
		budget::BudgetConfig,
		mcp::{DEFAULT_MCP_SERVERS, McpServerSpec},
		model::{ANTHROPIC_DEFAULT_MODEL, ModelSpec, OPENAI_DEFAULT_MODEL},
		swarm::SwarmConfig,
		tui::Verbosity,
	},
};

mod load;
pub(crate) use load::key_lookup_message;

const ENV_FILE_NAME: &str = ".env.toml";
/// Committed template suffixes that must never be loaded as live credentials.
const TEMPLATE_SUFFIXES: &[&str] = &[".example", ".sample", ".template", ".dist", ".schema"];
/// How many directories up from the current one a project's files are looked for.
const MAX_ANCESTOR_DEPTH: usize = 7;

/// Which API the orchestrator talks to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
	/// OpenAI's own API (`OPENAI_API_KEY`).
	OpenAi,
	/// Anthropic's Messages API (`ANTHROPIC_API_KEY`).
	Anthropic,
	/// Any endpoint that speaks the OpenAI API: `personal` and `or_url` in a config file.
	#[default]
	#[serde(alias = "openai-compatible")]
	Compatible,
	/// The model on this machine ([`crate::loop_v1::local`]): what no key at all comes to, and
	/// what `provider = "local"` asks for.
	#[serde(alias = "liquid")]
	Local,
}

impl Provider {
	/// The provider for a key that names none: an address means "compatible", and Anthropic
	/// signs its keys `sk-ant-`.
	fn for_key(api_key: &str, base_url: &str) -> Self {
		if !base_url.trim().is_empty() {
			Self::Compatible
		} else if api_key.starts_with("sk-ant-") {
			Self::Anthropic
		} else {
			Self::OpenAi
		}
	}

	/// The model used when nothing names one.
	pub fn default_model(self) -> ModelSpec {
		match self {
			Self::OpenAi => ModelSpec::Custom(OPENAI_DEFAULT_MODEL.to_string()),
			Self::Anthropic => ModelSpec::Custom(ANTHROPIC_DEFAULT_MODEL.to_string()),
			Self::Compatible => ModelSpec::Kimi,
			Self::Local => ModelSpec::Local,
		}
	}
}

impl fmt::Display for Provider {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(match self {
			Self::OpenAi => "openai",
			Self::Anthropic => "anthropic",
			Self::Compatible => "openai-compatible",
			Self::Local => "local",
		})
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct McpConfig {
	/// Defer MCP process startup and schema discovery until `/mcp on`. This is the default:
	/// nothing is spawned at launch. `lazy = false` connects the configured servers during boot.
	#[serde(default = "lazy_by_default")]
	pub lazy: bool,
}

fn lazy_by_default() -> bool {
	true
}

impl Default for McpConfig {
	fn default() -> Self {
		Self { lazy: true }
	}
}

/// Whether the memory file is kept. It holds the notes the model chose to save and a ledger of
/// what each run cost, in one SQLite file; never a prompt or a file's contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct MemoryConfig {
	/// On until `enabled = false`. Turning it off leaves the file as it is.
	pub enabled: bool,
}

impl Default for MemoryConfig {
	fn default() -> Self {
		Self { enabled: true }
	}
}

/// How often the agent loop runs the watches that are due, while the TUI is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct WatchConfig {
	/// Minutes between looks; `0` turns the tick off, and nothing runs on its own.
	pub interval_minutes: u32,
}

impl Default for WatchConfig {
	fn default() -> Self {
		Self {
			interval_minutes: 15,
		}
	}
}

/// What a wargame runs to. A game spends on every turn and every side; the cap is what stops it,
/// and the game says so when it stops there.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default)]
pub struct WargameConfig {
	/// The most one game may spend, in dollars (`max_cost_usd` in `[wargame]`). A scenario may
	/// name its own.
	pub max_cost_usd: f64,
}

impl Default for WargameConfig {
	fn default() -> Self {
		Self { max_cost_usd: 1.0 }
	}
}

/// A key for each lookup that can use one. Every lookup works without its key and says which
/// source answered; a key adds one, or lifts a limit.
///
/// `Debug` names the keys that are set. It never prints one, so that the configuration can be
/// shown.
#[derive(Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Keys {
	pub brave: Option<String>,
	pub tavily: Option<String>,
	pub api_data_gov: Option<String>,
	pub virustotal: Option<String>,
	pub sam_gov: Option<String>,
	pub courtlistener: Option<String>,
	/// Not a key, but kept with them: who the SEC may contact about this program's requests,
	/// which its fair access rule asks every automated client to declare in its User-Agent.
	pub edgar_contact: Option<String>,
}

impl Keys {
	/// Each key with the variable a shell can set it in.
	pub(crate) const VARIABLES: [(&'static str, &'static str); 7] = [
		("brave", "BRAVE_API_KEY"),
		("tavily", "TAVILY_API_KEY"),
		("api_data_gov", "API_DATA_GOV_KEY"),
		("virustotal", "VIRUSTOTAL_API_KEY"),
		("sam_gov", "SAM_GOV_API_KEY"),
		("courtlistener", "COURTLISTENER_API_KEY"),
		("edgar_contact", "EDGAR_CONTACT"),
	];

	/// The names of the keys that are set.
	pub(crate) fn named(&self) -> Vec<&'static str> {
		Self::VARIABLES
			.iter()
			.filter(|(name, _)| self.get(name).is_some())
			.map(|(name, _)| *name)
			.collect()
	}

	/// A key by its name in the table, when it is set.
	pub(crate) fn get(&self, name: &str) -> Option<&str> {
		match name {
			"brave" => self.brave.as_deref(),
			"tavily" => self.tavily.as_deref(),
			"api_data_gov" => self.api_data_gov.as_deref(),
			"virustotal" => self.virustotal.as_deref(),
			"sam_gov" => self.sam_gov.as_deref(),
			"courtlistener" => self.courtlistener.as_deref(),
			"edgar_contact" => self.edgar_contact.as_deref(),
			_ => None,
		}
	}

	/// The keys that are set, to take them out of what a source says back.
	pub(crate) fn values(&self) -> Vec<&str> {
		Self::VARIABLES
			.iter()
			.filter_map(|(name, _)| self.get(name))
			.collect()
	}

	fn set(&mut self, name: &str, value: String) {
		match name {
			"brave" => self.brave = Some(value),
			"tavily" => self.tavily = Some(value),
			"api_data_gov" => self.api_data_gov = Some(value),
			"virustotal" => self.virustotal = Some(value),
			"sam_gov" => self.sam_gov = Some(value),
			"courtlistener" => self.courtlistener = Some(value),
			"edgar_contact" => self.edgar_contact = Some(value),
			_ => {}
		}
	}

	/// `text` with every key of this set that is in it taken out. A source that refuses a
	/// request sometimes says the key back.
	pub(crate) fn redact(&self, text: &str) -> String {
		let mut out = text.to_string();
		for key in self.values() {
			// A few characters could be anything; a key worth hiding is longer.
			if key.len() >= 8 {
				out = out.replace(key, "[key]");
			}
		}
		out
	}

	/// A key with nothing in it is none.
	fn sanitized(mut self) -> Self {
		for name in self.named() {
			// Only a key that is set comes back, and set in its turn.
			let trimmed = self.get(name).unwrap_or_default().trim().to_string();
			self.set(name, trimmed);
		}
		for key in [
			&mut self.brave,
			&mut self.tavily,
			&mut self.api_data_gov,
			&mut self.virustotal,
			&mut self.sam_gov,
			&mut self.courtlistener,
			&mut self.edgar_contact,
		] {
			if key.as_deref().is_some_and(str::is_empty) {
				*key = None;
			}
		}
		self
	}
}

impl fmt::Debug for Keys {
	/// The keys that are set, by name. A key is never printed.
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("Keys").field("set", &self.named()).finish()
	}
}

/// Typed configuration & model provider credentials.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Env {
	/// Provider API key (`personal` or `api_key` in a config file). Empty until the loader finds
	/// one, which may be somewhere else.
	#[serde(rename = "personal", alias = "api_key", default)]
	pub api_key: String,
	/// Base URL (`or_url` or `base_url` in a config file). Empty means the provider's own.
	#[serde(rename = "or_url", alias = "base_url", default)]
	pub base_url: String,
	/// Which API the key unlocks.
	#[serde(default)]
	pub provider: Provider,
	/// Startup model preset or custom model ID (`kimi`, `glm`, `cheap`, or `provider/model`).
	#[serde(default)]
	pub model: ModelSpec,
	/// Where the key came from, for the banner (`OPENAI_API_KEY`, `./.env.toml`).
	#[serde(skip)]
	pub source: String,
	/// Optional initial TUI verbosity (`verbose`, `full`, or `compact`).
	#[serde(default)]
	pub verbosity: Verbosity,
	/// Optional top-level turn limit shorthand (`max_turns = 300`), overriding `budget.max_turns`.
	#[serde(default)]
	pub max_turns: Option<usize>,
	/// Optional execution budget table (`[budget]` in a config file).
	#[serde(default)]
	pub budget: BudgetConfig,
	/// Optional top-level compaction mode shorthand (`compaction_mode = "aggressive"`).
	#[serde(default)]
	pub compaction_mode: Option<CompactionMode>,
	/// Optional context compaction & compression configuration (`compaction = "ultra"` or `[compaction]`).
	#[serde(default)]
	pub compaction: CompactionConfig,
	/// Optional list of external MCP servers. Omitted, the built-in set is available to
	/// `/mcp on`; `mcp_servers = []` means none at all, not even on demand.
	#[serde(default)]
	pub mcp_servers: Option<Vec<McpServerSpec>>,
	/// MCP lifecycle settings (`[mcp]` in a config file).
	#[serde(default)]
	pub mcp: McpConfig,
	/// Optional swarm/Mayor orchestration defaults (`[swarm]` in a config file).
	#[serde(default)]
	pub swarm: SwarmConfig,
	/// The provider's image model for `image_gen` (`image_model` in a config file, or
	/// `REFINERY_IMAGE_MODEL`). OpenAI's `gpt-image-1` when none is named and the provider is
	/// OpenAI's; on another endpoint, none until one is named.
	#[serde(default)]
	pub image_model: Option<String>,
	/// Memory settings (`[memory]` in a config file).
	#[serde(default)]
	pub memory: MemoryConfig,
	/// What a wargame runs to (`[wargame]` in a config file).
	#[serde(default)]
	pub wargame: WargameConfig,
	/// Keys for the lookups that can use one (`[keys]` in a config file).
	#[serde(default)]
	pub keys: Keys,
	/// How often the loop runs the watches that are due (`[watch]` in a config file).
	#[serde(default)]
	pub watch: WatchConfig,
}

/// Where this OS keeps the user's refinery configuration: `%APPDATA%\refinery`,
/// `~/Library/Application Support/refinery`, or `$XDG_CONFIG_HOME/refinery`.
pub(crate) fn user_config_dir() -> Option<PathBuf> {
	load::user_config_dir()
}

/// Where this OS keeps the user's refinery data: `%LOCALAPPDATA%\refinery`,
/// `~/Library/Application Support/refinery`, or `$XDG_DATA_HOME/refinery`.
pub(crate) fn user_data_dir() -> Option<PathBuf> {
	load::user_data_dir()
}

impl Env {
	/// Resolved MCP server list (`mcp_servers` from config if set, otherwise [`DEFAULT_MCP_SERVERS`]).
	pub fn effective_mcp_servers(&self) -> &[McpServerSpec] {
		self.mcp_servers.as_deref().unwrap_or(DEFAULT_MCP_SERVERS)
	}

	/// The provider and where its key came from, for the banner: `openai · OPENAI_API_KEY`.
	pub fn provider_line(&self) -> String {
		format!("{} · {}", self.provider, self.source)
	}

	/// Assemble the configuration from the environment and the files around the current directory.
	///
	/// Template files (`*.example`, `*.sample`, …) are never accepted, even when they contain
	/// otherwise valid TOML. This keeps placeholder credentials out of the live session.
	pub fn new() -> Result<Self> {
		load::load()
	}

	/// Parse [`Env`] from the TOML text of one config file, normalizing top-level keys
	/// case-insensitively. [`Env::new`] layers several files instead; this reads one.
	#[cfg(test)]
	pub fn from_toml_str(raw: &str) -> Result<Self> {
		let env = Self::from_table(normalize_table(toml::from_str(raw)?))?;
		if env.api_key.trim().is_empty() && env.provider != Provider::Local {
			return Err("`personal` (API key) must not be empty".into());
		}
		// An unnamed key with no address already fell back to its shape, so only a named
		// `compatible` can get here without one.
		if env.provider == Provider::Compatible && env.base_url.trim().is_empty() {
			return Err(
				"`or_url` (base URL) must not be empty with `provider = \"compatible\"`"
					.into(),
			);
		}
		Ok(env)
	}

	/// Build [`Env`] from a table whose top-level keys are already normalized. The key may be
	/// missing here: the loader fills it in from wherever it is found.
	fn from_table(table: toml::Table) -> Result<Self> {
		let provider_named = table.contains_key("provider");
		let model_named = table.contains_key("model");
		let mut env: Self = toml::Value::Table(table).try_into()?;
		if !provider_named && !env.api_key.trim().is_empty() {
			env.provider = Provider::for_key(&env.api_key, &env.base_url);
		}
		// The presets are OpenRouter IDs, so they only fit a compatible endpoint.
		if !model_named && env.provider != Provider::Compatible {
			env.model = env.provider.default_model();
		}
		if let Some(top_turns) = env.max_turns {
			env.budget.max_turns = top_turns;
		}
		env.budget = env.budget.sanitized();
		if let Some(top_mode) = env.compaction_mode {
			if env.compaction == CompactionConfig::default() {
				env.compaction = CompactionConfig::for_mode(top_mode);
			} else {
				env.compaction.mode = top_mode;
			}
		}
		env.compaction = env.compaction.sanitized();
		env.swarm = env.swarm.sanitized();
		env.keys = env.keys.sanitized();

		Ok(env)
	}
}

/// Lowercase the top-level keys, and turn `compaction = "mode"` into a table.
fn normalize_table(table: toml::Table) -> toml::Table {
	table
		.into_iter()
		.map(|(key, value)| {
			let key_lower = key.trim().to_ascii_lowercase();
			let value = if key_lower == "compaction" {
				match value {
					toml::Value::String(mode_str) => {
						let mut compact_table = toml::map::Map::new();
						compact_table
							.insert("mode".to_string(), toml::Value::String(mode_str));
						toml::Value::Table(compact_table)
					}
					other => other,
				}
			} else {
				value
			};
			(key_lower, value)
		})
		.collect()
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

#[cfg(test)]
mod tests {
	use super::*;

	use std::sync::atomic::{AtomicU64, Ordering};

	static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

	/// Isolated fixture directory removed on drop, even if an assertion fails.
	struct ScopedTempDir(PathBuf);

	impl ScopedTempDir {
		fn new(tag: &str) -> Self {
			let path = std::env::temp_dir().join(format!(
				"loop-dotenv-{tag}-{}-{}",
				std::process::id(),
				TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed)
			));
			fs::create_dir_all(&path).unwrap();
			Self(path)
		}

		fn path(&self) -> &Path {
			&self.0
		}
	}

	impl Drop for ScopedTempDir {
		fn drop(&mut self) {
			let _ = fs::remove_dir_all(&self.0);
		}
	}

	#[test]
	fn template_config_names_are_never_treated_as_real() {
		for name in [
			".env.toml.example",
			".env.toml.sample",
			".env.toml.template",
			".env.example",
			"config.json.example",
			".ENV.TOML.EXAMPLE",
		] {
			assert!(
				!is_real_file(Path::new(name), ENV_FILE_NAME),
				"{name} must be ignored"
			);
		}
		assert!(is_real_file(Path::new(".env.toml"), ENV_FILE_NAME));
	}

	#[cfg(unix)]
	#[test]
	fn symlinked_template_is_ignored() {
		use std::os::unix::fs::symlink;

		let root = ScopedTempDir::new("symlink-template");
		fs::write(root.path().join(".env.toml.example"), "personal = \"x\"").unwrap();
		symlink(
			root.path().join(".env.toml.example"),
			root.path().join(".env.toml"),
		)
		.unwrap();
		assert!(file_in(root.path(), ENV_FILE_NAME).is_none());
	}

	#[test]
	fn parses_git_native_swarm_startup_configuration() {
		let env = Env::from_toml_str(
			r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"

			[swarm]
			mode = "mayor"
			max_depth = 3
			auto_worktree = true
			auto_refinery = true
			witness_enabled = true
			"#,
		)
		.unwrap();
		assert_eq!(
			env.swarm.mode,
			crate::loop_v1::swarm::OrchestratorMode::Mayor
		);
		assert_eq!(env.swarm.max_depth, 3);
		assert!(env.swarm.auto_worktree);
		assert!(env.swarm.auto_refinery);
	}

	#[test]
	fn parses_case_insensitive_keys_and_optional_typed_preferences() {
		let src = r#"
			# Provider configuration
			PERSONAL = "sk-test-123" # inline comment
			Or_Url = 'https://openrouter.ai/api/v1'
			MODEL = "kimi"
			VERBOSITY = "compact"
		"#;

		let env = Env::from_toml_str(src).unwrap();
		assert_eq!(env.api_key, "sk-test-123");
		assert_eq!(env.base_url, "https://openrouter.ai/api/v1");
		assert_eq!(env.provider, Provider::Compatible);
		assert_eq!(env.model, ModelSpec::Kimi);
		assert_eq!(env.verbosity, Verbosity::Compact);
	}

	#[test]
	fn a_key_without_an_address_is_openai_unless_anthropic_signed_it() {
		let openai = Env::from_toml_str(r#"personal = "sk-ok""#).unwrap();
		assert_eq!(openai.provider, Provider::OpenAi);
		assert_eq!(openai.base_url, "");

		let anthropic = Env::from_toml_str(r#"personal = "sk-ant-ok""#).unwrap();
		assert_eq!(anthropic.provider, Provider::Anthropic);
		assert_eq!(anthropic.model, Provider::Anthropic.default_model());

		let named = Env::from_toml_str(
			r#"
			personal = "sk-ok"
			provider = "anthropic"
			"#,
		)
		.unwrap();
		assert_eq!(named.provider, Provider::Anthropic);

		let nameless = Env::from_toml_str(r#"personal = "sk-ok""#).unwrap();
		assert_eq!(nameless.model, Provider::OpenAi.default_model());

		assert!(
			Env::from_toml_str("personal = \"sk-ok\"\nprovider = \"compatible\"").is_err()
		);
	}

	#[test]
	fn defaults_model_and_verbosity_when_omitted_and_rejects_empty_keys() {
		let minimal = r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
		"#;
		let env = Env::from_toml_str(minimal).unwrap();
		assert_eq!(env.model, ModelSpec::Kimi);
		assert_eq!(env.verbosity, Verbosity::Verbose);

		assert!(Env::from_toml_str(r#"personal = """#).is_err());
	}

	#[test]
	fn parses_budget_table_and_top_level_max_turns_override() {
		let src = r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			max_turns = 450

			[budget]
			subagent_max_turns = 200
			subagent_max_tokens = 225000
			subagent_max_cost_usd = 0.75
			max_turn_tokens = 300000
			max_session_cost_usd = 15.0
		"#;
		let env = Env::from_toml_str(src).unwrap();
		assert_eq!(env.budget.max_turns, 450);
		assert_eq!(env.budget.subagent_max_turns, 200);
		assert_eq!(env.budget.subagent_max_tokens, Some(225_000));
		assert_eq!(env.budget.subagent_max_cost_usd, Some(0.75));
		assert_eq!(env.budget.max_turn_tokens, Some(300_000));
		assert_eq!(env.budget.max_session_cost_usd, Some(15.0));
	}

	#[test]
	fn supports_custom_and_empty_mcp_servers_override() {
		let default_env = Env::from_toml_str(
			r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			"#,
		)
		.unwrap();
		assert_eq!(default_env.effective_mcp_servers(), DEFAULT_MCP_SERVERS);

		let disabled_env = Env::from_toml_str(
			r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			mcp_servers = []
			"#,
		)
		.unwrap();
		assert!(disabled_env.effective_mcp_servers().is_empty());

		let custom_env = Env::from_toml_str(
			r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"

			[[mcp_servers]]
			name = "git"
			command = "uvx mcp-server-git"
			"#,
		)
		.unwrap();
		assert_eq!(custom_env.effective_mcp_servers().len(), 1);
		assert_eq!(custom_env.effective_mcp_servers()[0].name, "git");
	}

	#[test]
	fn keys_are_named_and_never_printed() {
		let base = "personal = \"sk-ok\"\nor_url = \"https://example.com/v1\"";
		assert_eq!(
			Env::from_toml_str(base).unwrap().keys,
			Keys::default(),
			"none is set unless the file names one"
		);
		let env = Env::from_toml_str(&format!(
			"{base}\n\n[keys]\nbrave = \"  BSAsecret0123456789  \"\ntavily = \"   \"\nsam_gov = \"GSsecret9876543210\""
		))
		.unwrap();
		assert_eq!(env.keys.get("brave"), Some("BSAsecret0123456789"));
		assert_eq!(env.keys.get("tavily"), None, "nothing in it is none");
		assert_eq!(env.keys.named(), vec!["brave", "sam_gov"]);
		let shown = format!("{env:?}");
		for secret in ["BSAsecret0123456789", "GSsecret9876543210"] {
			assert!(!shown.contains(secret), "{secret} was printed: {shown}");
		}
		assert!(
			shown.contains("Keys { set: [\"brave\", \"sam_gov\"] }"),
			"{shown}"
		);
	}

	#[test]
	fn an_image_model_is_named_or_left_to_the_provider() {
		let base = "personal = \"sk-ok\"\nor_url = \"https://example.com/v1\"";
		assert_eq!(Env::from_toml_str(base).unwrap().image_model, None);
		assert_eq!(
			Env::from_toml_str(&format!("{base}\nimage_model = \"some-image-model\""))
				.unwrap()
				.image_model
				.as_deref(),
			Some("some-image-model")
		);
	}

	#[test]
	fn the_watch_tick_is_fifteen_minutes_until_the_file_says_otherwise() {
		let base = "personal = \"sk-ok\"\nor_url = \"https://example.com/v1\"";
		assert_eq!(Env::from_toml_str(base).unwrap().watch.interval_minutes, 15);
		let off =
			Env::from_toml_str(&format!("{base}\n\n[watch]\ninterval_minutes = 0")).unwrap();
		assert_eq!(off.watch.interval_minutes, 0, "zero turns the tick off");
		let slow =
			Env::from_toml_str(&format!("{base}\n\n[watch]\ninterval_minutes = 90")).unwrap();
		assert_eq!(slow.watch.interval_minutes, 90);
	}

	#[test]
	fn local_needs_no_key_and_names_the_local_model() {
		let env = Env::from_toml_str("provider = \"local\"").unwrap();
		assert_eq!(env.provider, Provider::Local);
		assert_eq!(env.model, ModelSpec::Local);
		assert!(env.api_key.is_empty());
		// `liquid` is accepted as a plainer word for it.
		assert_eq!(
			Env::from_toml_str("provider = \"liquid\"")
				.unwrap()
				.provider,
			Provider::Local
		);

		// The other providers still want a key.
		assert!(Env::from_toml_str("provider = \"openai\"").is_err());
	}

	#[test]
	fn compaction_defaults_to_balanced_mode() {
		let env = Env::from_toml_str(
			r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			"#,
		)
		.unwrap();
		assert_eq!(env.compaction_mode, None);
		assert_eq!(env.compaction.mode, CompactionMode::Balanced);
		assert_eq!(env.compaction, CompactionConfig::default());
	}

	#[test]
	fn compaction_string_shorthand_accepts_canonical_names_and_aliases() {
		let ultra = Env::from_toml_str(
			r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			compaction = "ultra"
			"#,
		)
		.unwrap();
		assert_eq!(ultra.compaction.mode, CompactionMode::Ultra);
		assert_eq!(
			ultra.compaction,
			CompactionConfig::for_mode(CompactionMode::Ultra)
		);

		let aggressive = Env::from_toml_str(
			r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			COMPACTION = "agg"
			"#,
		)
		.unwrap();
		assert_eq!(aggressive.compaction.mode, CompactionMode::Aggressive);
		assert_eq!(
			aggressive.compaction,
			CompactionConfig::for_mode(CompactionMode::Aggressive)
		);
	}

	#[test]
	fn compaction_table_supports_mode_and_partial_field_overrides() {
		let env = Env::from_toml_str(
			r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"

			[compaction]
			mode = "aggressive"
			keep_messages = 8
			auto_compact_tokens = 14000
			"#,
		)
		.unwrap();
		let preset = CompactionConfig::for_mode(CompactionMode::Aggressive);
		assert_eq!(env.compaction.mode, CompactionMode::Aggressive);
		assert_eq!(env.compaction.keep_messages, 8);
		assert_eq!(env.compaction.auto_compact_tokens, 14_000);
		assert_eq!(env.compaction.auto_prune_tokens, preset.auto_prune_tokens);
		assert_eq!(
			env.compaction.intra_turn_prune_tokens,
			preset.intra_turn_prune_tokens
		);
		assert!(env.compaction.compact_rollup);
	}

	#[test]
	fn top_level_compaction_mode_overrides_table_mode_and_applies_to_shorthand() {
		let env = Env::from_toml_str(
			r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			compaction_mode = "ultra"

			[compaction]
			mode = "balanced"
			keep_messages = 12
			"#,
		)
		.unwrap();
		assert_eq!(env.compaction.mode, CompactionMode::Ultra);
		assert_eq!(env.compaction.keep_messages, 12);

		let shorthand = Env::from_toml_str(
			r#"
			personal = "sk-ok"
			or_url = "https://example.com/v1"
			compaction_mode = "agg"
			"#,
		)
		.unwrap();
		assert_eq!(
			shorthand.compaction,
			CompactionConfig::for_mode(CompactionMode::Aggressive)
		);
	}

	#[test]
	fn mcp_is_off_at_launch_unless_asked_for() {
		let base = [
			r#"personal = "sk-test""#,
			r#"or_url = "https://openrouter.ai/api/v1""#,
		]
		.join("\n");
		// Nothing is spawned at launch by default; the servers wait for `/mcp on`.
		let lazy = Env::from_toml_str(&base).unwrap();
		assert!(lazy.mcp.lazy);
		assert_eq!(lazy.effective_mcp_servers(), DEFAULT_MCP_SERVERS);
		// `[mcp] lazy = false` is how a launch gets them back.
		let eager =
			Env::from_toml_str(&[base.as_str(), "[mcp]", "lazy = false"].join("\n")).unwrap();
		assert!(!eager.mcp.lazy);
	}
}
