//! Environment, credentials, and optional session defaults loaded from `.env.toml`.
//!
//! Searches upward from the current working directory (up to [`MAX_ANCESTOR_DEPTH`]
//! levels) for a real `.env.toml` configuration file deserialized via `serde`.
//! Committed templates such as `.env.toml.example` are never discovered or read.

use std::{
	fs,
	path::{Path, PathBuf},
};

use serde::Deserialize;

use crate::{
	Result,
	loop_v1::{
		agent::prune::{CompactionConfig, CompactionMode},
		budget::BudgetConfig,
		mcp::{DEFAULT_MCP_SERVERS, McpServerSpec},
		model::ModelSpec,
		swarm::SwarmConfig,
		tui::Verbosity,
	},
};
const ENV_FILE_NAME: &str = ".env.toml";
/// Committed template suffixes that must never be loaded as live credentials.
const TEMPLATE_SUFFIXES: &[&str] = &[".example", ".sample", ".template", ".dist", ".schema"];
const MAX_ANCESTOR_DEPTH: usize = 7;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct McpConfig {
	/// Defer MCP process startup and schema discovery until `/mcp discover`.
	#[serde(default)]
	pub lazy: bool,
}

/// Typed configuration & model provider credentials loaded from `.env.toml`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Env {
	/// Provider API key (`personal` or `api_key` in `.env.toml`).
	#[serde(rename = "personal", alias = "api_key")]
	pub api_key: String,
	/// OpenAI-compatible base URL (`or_url` or `base_url` in `.env.toml`).
	#[serde(rename = "or_url", alias = "base_url")]
	pub base_url: String,
	/// Optional startup model preset or custom model ID (`kimi`, `glm`, `cheap`, or `provider/model`).
	#[serde(default)]
	pub model: ModelSpec,
	/// Optional initial TUI verbosity (`verbose`, `full`, or `compact`).
	#[serde(default)]
	pub verbosity: Verbosity,
	/// Optional top-level turn limit shorthand (`max_turns = 300`), overriding `budget.max_turns`.
	#[serde(default)]
	pub max_turns: Option<usize>,
	/// Optional execution budget table (`[budget]` in `.env.toml`).
	#[serde(default)]
	pub budget: BudgetConfig,
	/// Optional top-level compaction mode shorthand (`compaction_mode = "aggressive"`).
	#[serde(default)]
	pub compaction_mode: Option<CompactionMode>,
	/// Optional context compaction & compression configuration (`compaction = "ultra"` or `[compaction]`).
	#[serde(default)]
	pub compaction: CompactionConfig,
	/// Optional override list of external MCP servers (`mcp_servers = []` disables all defaults).
	#[serde(default)]
	pub mcp_servers: Option<Vec<McpServerSpec>>,
	/// MCP lifecycle settings (`[mcp]` in `.env.toml`).
	#[serde(default)]
	pub mcp: McpConfig,
	/// Optional swarm/Mayor orchestration defaults (`[swarm]` in `.env.toml`).
	#[serde(default)]
	pub swarm: SwarmConfig,
}

impl Env {
	/// Resolved MCP server list (`mcp_servers` from `.env.toml` if configured, otherwise [`DEFAULT_MCP_SERVERS`]).
	pub fn effective_mcp_servers(&self) -> &[McpServerSpec] {
		self.mcp_servers.as_deref().unwrap_or(DEFAULT_MCP_SERVERS)
	}

	/// Discover a real `.env.toml` from the current directory or its ancestors and parse configuration.
	///
	/// Template files (`*.example`, `*.sample`, …) are never accepted, even when they contain
	/// otherwise valid TOML. This keeps placeholder credentials out of the live session.
	pub fn new() -> Result<Self> {
		let cwd = Path::new(".").canonicalize()?;
		let path = find_env_file(&cwd).ok_or_else(|| {
			format!(
				"could not find a real `{ENV_FILE_NAME}` within {MAX_ANCESTOR_DEPTH} ancestor levels of '{}'",
				cwd.display()
			)
		})?;
		if !is_real_env_file(&path) {
			return Err(format!(
				"refusing to load template file `{}` as `{ENV_FILE_NAME}`",
				path.display()
			)
			.into());
		}

		let raw = fs::read_to_string(&path)
			.map_err(|e| format!("failed to read '{}': {e}", path.display()))?;
		Self::from_toml_str(&raw).map_err(|e| {
			format!("invalid `{ENV_FILE_NAME}` at '{}': {e}", path.display()).into()
		})
	}

	/// Parse [`Env`] from raw TOML text, normalizing top-level keys case-insensitively.
	pub fn from_toml_str(raw: &str) -> Result<Self> {
		let table: toml::Table = toml::from_str(raw)?;
		let mut normalized = toml::Table::new();

		for (key, value) in table {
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
			normalized.insert(key_lower, value);
		}

		let mut env: Self = toml::Value::Table(normalized).try_into()?;
		if env.api_key.trim().is_empty() {
			return Err("`personal` (API key) must not be empty".into());
		}
		if env.base_url.trim().is_empty() {
			return Err("`or_url` (base URL) must not be empty".into());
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

		Ok(env)
	}
}

/// True only for a real `.env.toml` file name (case-sensitive), never a template copy.
fn is_real_env_file(path: &Path) -> bool {
	let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
		return false;
	};
	let lower = name.to_ascii_lowercase();
	if TEMPLATE_SUFFIXES
		.iter()
		.any(|suffix| lower.ends_with(suffix))
	{
		return false;
	}
	name == ENV_FILE_NAME
}

/// Return `dir/.env.toml` only when it is a regular real config file (including through symlinks).
fn env_file_in(dir: &Path) -> Option<PathBuf> {
	let candidate = dir.join(ENV_FILE_NAME);
	if !candidate.is_file() || !is_real_env_file(&candidate) {
		return None;
	}
	// A symlink named `.env.toml` must not silently resolve to a template file.
	let resolved = fs::canonicalize(&candidate).ok()?;
	is_real_env_file(&resolved).then_some(candidate)
}

/// Locate a real `.env.toml` by checking each ancestor directory directly first (O(depth)),
/// then falling back to immediate child directories of those ancestors for workspace layouts
/// where the config lives in a sibling directory.
fn find_env_file(start_dir: &Path) -> Option<PathBuf> {
	for ancestor in start_dir.ancestors().take(MAX_ANCESTOR_DEPTH) {
		if let Some(path) = env_file_in(ancestor) {
			return Some(path);
		}
	}

	for ancestor in start_dir.ancestors().take(MAX_ANCESTOR_DEPTH) {
		let Ok(entries) = ancestor.read_dir() else {
			continue;
		};
		let mut subdirs: Vec<PathBuf> = entries
			.filter_map(std::result::Result::ok)
			.map(|e| e.path())
			.filter(|p| p.is_dir())
			.collect();
		subdirs.sort();

		for subdir in subdirs {
			if let Some(candidate) = env_file_in(&subdir) {
				return Some(candidate);
			}
		}
	}

	None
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

	fn write_fixture(path: &Path) {
		// Placeholder-only values; these files are never used as live credentials.
		fs::write(
			path,
			"personal = \"sk-placeholder\"\nor_url = \"https://example.invalid/v1\"\n",
		)
		.unwrap();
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
			assert!(!is_real_env_file(Path::new(name)), "{name} must be ignored");
		}
		assert!(is_real_env_file(Path::new(".env.toml")));
	}

	#[test]
	fn discovery_never_selects_example_config_files() {
		let root = ScopedTempDir::new("examples-only");
		let start = root.path().join("start");
		fs::create_dir_all(&start).unwrap();
		for path in [
			root.path().join(".env.toml.example"),
			start.join(".env.toml.example"),
			start.join(".env.example"),
			start.join("config.json.example"),
		] {
			write_fixture(&path);
		}

		let found = find_env_file(&start);
		// A real config in an unrelated ancestor is fine; fixture templates are not.
		assert!(found.as_deref().map(is_real_env_file).unwrap_or(true));
		assert!(
			found
				.as_deref()
				.and_then(Path::parent)
				.is_none_or(|parent| parent != root.path() && parent != start)
		);
	}

	#[cfg(unix)]
	#[test]
	fn symlinked_template_is_ignored() {
		use std::os::unix::fs::symlink;

		let root = ScopedTempDir::new("symlink-template");
		write_fixture(&root.path().join(".env.toml.example"));
		symlink(
			root.path().join(".env.toml.example"),
			root.path().join(".env.toml"),
		)
		.unwrap();
		assert!(env_file_in(root.path()).is_none());
	}

	#[test]
	fn discovery_prefers_real_config_over_example_siblings() {
		let root = ScopedTempDir::new("prefer-real");
		let start = root.path().join("start");
		let example_sibling = root.path().join("a-example");
		let real_sibling = root.path().join("b-real");
		for dir in [&start, &example_sibling, &real_sibling] {
			fs::create_dir_all(dir).unwrap();
		}
		write_fixture(&start.join(".env.toml.example"));
		write_fixture(&example_sibling.join(".env.toml.example"));
		write_fixture(&real_sibling.join(".env.toml.example"));
		write_fixture(&real_sibling.join(".env.toml"));

		let found = find_env_file(&start).expect("real sibling config must be discovered");
		assert_eq!(found, real_sibling.join(".env.toml"));
		let env = Env::from_toml_str(&fs::read_to_string(found).unwrap()).unwrap();
		assert_eq!(env.api_key, "sk-placeholder");
		assert_eq!(env.base_url, "https://example.invalid/v1");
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
		assert_eq!(env.model, ModelSpec::Kimi);
		assert_eq!(env.verbosity, Verbosity::Compact);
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
	fn mcp_lazy_mode_is_opt_in() {
		let base = [
			r#"personal = "sk-test""#,
			r#"or_url = "https://openrouter.ai/api/v1""#,
		]
		.join("\n");
		let eager = Env::from_toml_str(&base).unwrap();
		assert!(!eager.mcp.lazy);
		let lazy =
			Env::from_toml_str(&[base.as_str(), "[mcp]", "lazy = true"].join("\n")).unwrap();
		assert!(lazy.mcp.lazy);
	}
}
