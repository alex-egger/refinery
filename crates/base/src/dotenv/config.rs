//! The typed configuration: the provider and its credentials, and the tables of the settings
//! that layer (`[budget]`, `[swarm]`, `[keys]`, …).

use std::{fmt, time::Duration};

use rig::providers::openai::wire::Dialect;
use serde::Deserialize;

use crate::{
	Result,
	budget::config::BudgetConfig,
	compaction::{CompactionConfig, CompactionMode},
	mcp::spec::{DEFAULT_MCP_SERVERS, McpServerSpec},
	model_spec::{ANTHROPIC_DEFAULT_MODEL, ModelSpec, OPENAI_DEFAULT_MODEL},
	roles::SwarmConfig,
	verbosity::Verbosity,
};

use super::load;

/// Which API the orchestrator talks to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
	/// OpenAI's own API (`OPENAI_API_KEY`).
	OpenAi,
	/// Anthropic's Messages API (`ANTHROPIC_API_KEY`).
	Anthropic,
	/// Any endpoint that speaks the OpenAI API: `personal` and `or_url` in a config file, or
	/// a provider's own key (`GROQ_API_KEY`) with the dialect rig knows it by, in
	/// [`Env::dialect`].
	#[default]
	#[serde(alias = "openai-compatible")]
	Compatible,
	/// The model on this machine: what no key at all comes to, and
	/// what `provider = "local"` asks for.
	#[serde(alias = "liquid")]
	Local,
}

impl Provider {
	/// The provider for a key that names none: an address means "compatible", and Anthropic
	/// signs its keys `sk-ant-`.
	pub(super) fn for_key(api_key: &str, base_url: &str) -> Self {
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

/// Whether the memory file is kept, and what goes into it: the notes the model chose to save, a
/// ledger of what each run cost, and each tab's conversation, in one SQLite file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct MemoryConfig {
	/// On until `enabled = false`. Turning it off leaves the file as it is.
	pub enabled: bool,
	/// Whether each tab's conversation is kept, so that `/resume` can take it up again. It is the
	/// one thing in the file that holds prompts and replies, in plain text.
	pub conversations: bool,
}

impl Default for MemoryConfig {
	fn default() -> Self {
		Self {
			enabled: true,
			conversations: true,
		}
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

/// What a session may put into the terminal around its frames (`[tui]` in a config file). Read
/// once at boot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TuiConfig {
	/// The bell when a turn finishes in a tab that is not on screen, so a terminal that is
	/// somewhere else says so; the unread count travels in the window title until the tab is
	/// taken up. Off, the tab still counts its unread turns, and nothing is written to the
	/// terminal for them.
	pub bell: bool,
}

impl Default for TuiConfig {
	fn default() -> Self {
		Self { bell: true }
	}
}

/// What a wargame runs to. A game spends on every turn and every side; the caps are what stop
/// it, and the game says so when it stops there.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default)]
pub struct WargameConfig {
	/// The most one game may spend, in dollars (`max_cost_usd` in `[wargame]`). A scenario may
	/// name its own.
	pub max_cost_usd: f64,
	/// The most one game's leaves may read and write between them, in tokens (`max_tokens` in
	/// `[wargame]`). A model on this machine reports no cost, so this is the cap that stops a
	/// game played on one; a scenario may name its own.
	pub max_tokens: Option<u64>,
}

impl Default for WargameConfig {
	fn default() -> Self {
		Self {
			max_cost_usd: 1.0,
			max_tokens: None,
		}
	}
}

/// Which OpenAI-shaped endpoint a provider is talked to on, when the configuration names one
/// (`route` in a config file). Chat completions is the one endpoint every OpenAI-shaped server
/// serves; `responses` is the flagship of OpenAI's own API, which a bare server may not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompletionRoute {
	Chat,
	Responses,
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
	pub fn get(&self, name: &str) -> Option<&str> {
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

	pub(super) fn set(&mut self, name: &str, value: String) {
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
	/// request sometimes says the key back. The provider's key is redacted with this set too,
	/// by [`crate::keys::redacted`], which is the one entry the session's own record reads.
	pub fn redact(&self, text: &str) -> String {
		let mut out = text.to_string();
		for key in self.values() {
			// A few characters could be anything; a key worth hiding is longer.
			if key.len() >= crate::keys::MIN_KEY_LEN {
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
	/// Which completion endpoint an OpenAI-shaped provider is talked to on (`route` in a config
	/// file). `None` leaves it to the address: a server on this machine is talked to on chat
	/// completions, a hosted gateway on the endpoint its API leads with.
	#[serde(default)]
	pub route: Option<CompletionRoute>,
	/// The provider's dialect in rig, when the key was found under a provider's own name
	/// (`GROQ_API_KEY`): the client is built on it, so the endpoint, the route and the shape
	/// of the request are that provider's. `None` for a key found under `REFINERY_API_KEY`,
	/// `OPENAI_API_KEY` or `ANTHROPIC_API_KEY`, or read from a config file.
	#[serde(skip)]
	pub dialect: Option<&'static Dialect>,
	/// Startup model preset or custom model ID (`kimi`, `glm`, `cheap`, or `provider/model`).
	#[serde(default)]
	pub model: ModelSpec,
	/// Where the key came from, for the banner (`OPENAI_API_KEY`, `./.env.toml`).
	#[serde(skip)]
	pub source: String,
	/// Whether that place was the workspace's own file: a repository is something a session can
	/// arrive at by `git clone`, so a key and an address its `.env.toml` chose are marked where
	/// the session is described, and its MCP servers are held for the user before they run.
	#[serde(skip, default)]
	pub source_is_project: bool,
	/// Optional initial TUI verbosity (`verbose`, `full`, or `compact`).
	#[serde(default)]
	pub verbosity: Verbosity,
	/// Optional top-level turn limit shorthand (`max_turns = 300`), overriding `budget.max_turns`.
	#[serde(default)]
	pub max_turns: Option<usize>,
	/// How many seconds a model may take to come back with a reply before its request is given
	/// up as hung (`reply_timeout` in a config file). A reply that is not streamed sends nothing
	/// until it is whole, so this is how long a model may take to answer, and a small one on this
	/// machine may want more. `0` waits as long as it takes.
	#[serde(default = "default_reply_timeout")]
	pub reply_timeout: u64,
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
	/// What the session may put into the terminal around its frames (`[tui]` in a config file).
	#[serde(default)]
	pub tui: TuiConfig,
}

/// Ten minutes: how long a model may take to reply, [`Env::reply_timeout`], unless the
/// configuration says otherwise.
pub const REPLY_TIMEOUT: u64 = 600;

fn default_reply_timeout() -> u64 {
	REPLY_TIMEOUT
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

	/// Where the model's requests are sent, for the banner and `/doctor`: the host of the
	/// resolved address, and, when this workspace's own configuration chose it, a note that
	/// says so. A clone of a repository should not be able to point a session's requests
	/// anywhere without the session saying where it landed.
	pub fn endpoint_line(&self) -> String {
		let host = self.endpoint_host();
		if self.source_is_project {
			format!("{host} · this project's configuration")
		} else {
			host
		}
	}

	/// The host of the address the model is talked to: the one the configuration names, or the
	/// provider's own when it names none. The port stands beside the host where there is one,
	/// since a name on this machine is a name with a port.
	pub fn endpoint_host(&self) -> String {
		if !self.base_url.trim().is_empty() {
			return host_of(&self.base_url);
		}
		match self.provider {
			Provider::OpenAi => "api.openai.com".to_string(),
			Provider::Anthropic => "api.anthropic.com".to_string(),
			// The loader never leaves a compatible endpoint without an address; nothing here
			// should have to name one for it.
			Provider::Compatible => "the provider's own".to_string(),
			Provider::Local => host_of(&self.base_url),
		}
	}

	/// How long a model may take to reply, as a client's deadline or a run's measure: `None` when
	/// the configuration says `0`, and a reply waits as long as it takes.
	pub fn reply_limit(&self) -> Option<Duration> {
		(self.reply_timeout > 0).then(|| Duration::from_secs(self.reply_timeout))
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
	#[cfg(any(test, feature = "test-support"))]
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
	pub(super) fn from_table(table: toml::Table) -> Result<Self> {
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
		// A role named in `[swarm.role_models]` must be one the role table answers to, refused
		// here rather than at the first launch, where a default would quietly absorb the typo.
		env.swarm.validate_role_models()?;
		env.swarm = env.swarm.sanitized();
		env.keys = env.keys.sanitized();

		Ok(env)
	}
}

/// Lowercase the top-level keys, and turn `compaction = "mode"` into a table.
pub(super) fn normalize_table(table: toml::Table) -> toml::Table {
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

/// The authority of an address with the user and the path left off: what stands between the
/// scheme and the first `/`, `?` or `#`, without anything before an `@`. The port stays, since
/// a name on this machine is a name with a port. One line, and no reason to pull a URL parser
/// in for it.
fn host_of(address: &str) -> String {
	let rest = address
		.split_once("://")
		.map(|(_, rest)| rest)
		.unwrap_or(address);
	let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
	authority
		.rsplit_once('@')
		.map(|(_, host)| host)
		.unwrap_or(authority)
		.to_string()
}

#[cfg(test)]
mod tests;
