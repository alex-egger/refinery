//! Compression modes, runtime configuration, and per-pass pruning options.

use crate::Error;
use serde::{Deserialize, Deserializer, Serialize};
use std::str::FromStr;
use std::sync::{LazyLock, RwLock};

/// Minimum character length for a tool output to be considered for compaction/tombstoning.
pub const PRUNE_CHAR_THRESHOLD: usize = 240;

/// Default number of recent tool-result turns to keep completely untouched.
pub const DEFAULT_KEEP_TOOL_TURNS: usize = 2;

/// Selects one of the five context-compression presets.
///
/// The `Deserialize` implementation accepts every alias understood by
/// [`CompactionMode::parse`], so `.env.toml` values such as `mode = "agg"` or
/// `mode = "max"` work without callers having to normalize them first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CompactionMode {
	Off,
	Conservative,
	#[default]
	Balanced,
	Aggressive,
	Ultra,
}

impl CompactionMode {
	/// Parse a mode name, accepting case-insensitive canonical names and aliases.
	pub fn parse(raw: &str) -> Option<Self> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"off" | "none" | "disabled" | "manual" => Some(Self::Off),
			"conservative" | "gentle" | "low" | "safe" => Some(Self::Conservative),
			"balanced" | "default" | "normal" | "standard" => Some(Self::Balanced),
			"aggressive" | "agg" | "high" | "tight" => Some(Self::Aggressive),
			"ultra" | "max" | "extreme" | "maximum" => Some(Self::Ultra),
			_ => None,
		}
	}

	/// Canonical lowercase name used for serialization and display.
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Off => "off",
			Self::Conservative => "conservative",
			Self::Balanced => "balanced",
			Self::Aggressive => "aggressive",
			Self::Ultra => "ultra",
		}
	}
}

impl std::fmt::Display for CompactionMode {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(self.as_str())
	}
}

impl FromStr for CompactionMode {
	type Err = Error;

	fn from_str(s: &str) -> Result<Self, Self::Err> {
		Self::parse(s)
			.ok_or_else(|| format!("unknown compaction mode: {s:?}"))
			.map_err(Error::from)
	}
}

impl<'de> Deserialize<'de> for CompactionMode {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
	where
		D: Deserializer<'de>,
	{
		let raw = String::deserialize(deserializer)?;
		Self::parse(&raw).ok_or_else(|| {
			serde::de::Error::custom(format!("unknown compaction mode: {raw:?}"))
		})
	}
}

/// How much of a pruned tool output is retained in its tombstone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TombstoneStyle {
	#[default]
	Standard,
	Compact,
	Minimal,
}

/// Fully resolved, serializable compression settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompactionConfig {
	pub mode: CompactionMode,
	pub auto_enabled: bool,
	pub auto_prune_tokens: usize,
	pub auto_compact_tokens: usize,
	pub auto_compact_messages: usize,
	pub intra_turn_prune_tokens: usize,
	pub keep_messages: usize,
	pub keep_tool_turns: usize,
	pub prune_char_threshold: usize,
	pub compress_assistant_prose: bool,
	pub compact_rollup: bool,
}

impl Default for CompactionConfig {
	fn default() -> Self {
		Self::for_mode(CompactionMode::default())
	}
}

impl CompactionConfig {
	/// Return the crisp preset profile for `mode`.
	pub fn for_mode(mode: CompactionMode) -> Self {
		match mode {
			CompactionMode::Off => Self {
				mode,
				auto_enabled: false,
				auto_prune_tokens: 50_000,
				auto_compact_tokens: 100_000,
				auto_compact_messages: 80,
				intra_turn_prune_tokens: 160_000,
				keep_messages: 24,
				keep_tool_turns: 3,
				prune_char_threshold: 300,
				compress_assistant_prose: false,
				compact_rollup: false,
			},
			CompactionMode::Conservative => Self {
				mode,
				auto_enabled: true,
				auto_prune_tokens: 25_000,
				auto_compact_tokens: 50_000,
				auto_compact_messages: 40,
				intra_turn_prune_tokens: 140_000,
				keep_messages: 28,
				keep_tool_turns: 4,
				prune_char_threshold: 400,
				compress_assistant_prose: false,
				compact_rollup: false,
			},
			CompactionMode::Balanced => Self {
				mode,
				auto_enabled: true,
				auto_prune_tokens: 15_000,
				auto_compact_tokens: 35_000,
				auto_compact_messages: 30,
				intra_turn_prune_tokens: 95_000,
				keep_messages: 20,
				keep_tool_turns: 2,
				prune_char_threshold: 240,
				compress_assistant_prose: false,
				compact_rollup: false,
			},
			CompactionMode::Aggressive => Self {
				mode,
				auto_enabled: true,
				auto_prune_tokens: 8_000,
				auto_compact_tokens: 18_000,
				auto_compact_messages: 16,
				intra_turn_prune_tokens: 42_000,
				keep_messages: 10,
				keep_tool_turns: 1,
				prune_char_threshold: 120,
				compress_assistant_prose: true,
				compact_rollup: true,
			},
			CompactionMode::Ultra => Self {
				mode,
				auto_enabled: true,
				auto_prune_tokens: 2_500,
				auto_compact_tokens: 9_000,
				auto_compact_messages: 10,
				intra_turn_prune_tokens: 20_000,
				keep_messages: 6,
				keep_tool_turns: 0,
				prune_char_threshold: 60,
				compress_assistant_prose: true,
				compact_rollup: true,
			},
		}
	}

	/// Clamp every numeric knob into the range the pruning engine expects.
	pub fn sanitized(mut self) -> Self {
		self.auto_prune_tokens = self.auto_prune_tokens.max(500);
		self.auto_compact_tokens = self.auto_compact_tokens.max(1_000);
		self.auto_compact_messages = self.auto_compact_messages.max(2);
		self.intra_turn_prune_tokens = self.intra_turn_prune_tokens.max(4_000);
		self.keep_messages = self.keep_messages.clamp(2, 500);
		self.keep_tool_turns = self.keep_tool_turns.min(100);
		self.prune_char_threshold = self.prune_char_threshold.clamp(20, 50_000);
		self
	}
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawCompactionConfig {
	mode: Option<CompactionMode>,
	auto_enabled: Option<bool>,
	auto_prune_tokens: Option<usize>,
	auto_compact_tokens: Option<usize>,
	auto_compact_messages: Option<usize>,
	intra_turn_prune_tokens: Option<usize>,
	keep_messages: Option<usize>,
	keep_tool_turns: Option<usize>,
	prune_char_threshold: Option<usize>,
	compress_assistant_prose: Option<bool>,
	compact_rollup: Option<bool>,
}

impl<'de> Deserialize<'de> for CompactionConfig {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
	where
		D: Deserializer<'de>,
	{
		let raw = RawCompactionConfig::deserialize(deserializer)?;
		let mut cfg = Self::for_mode(raw.mode.unwrap_or_default());
		if let Some(v) = raw.auto_enabled {
			cfg.auto_enabled = v;
		}
		if let Some(v) = raw.auto_prune_tokens {
			cfg.auto_prune_tokens = v;
		}
		if let Some(v) = raw.auto_compact_tokens {
			cfg.auto_compact_tokens = v;
		}
		if let Some(v) = raw.auto_compact_messages {
			cfg.auto_compact_messages = v;
		}
		if let Some(v) = raw.intra_turn_prune_tokens {
			cfg.intra_turn_prune_tokens = v;
		}
		if let Some(v) = raw.keep_messages {
			cfg.keep_messages = v;
		}
		if let Some(v) = raw.keep_tool_turns {
			cfg.keep_tool_turns = v;
		}
		if let Some(v) = raw.prune_char_threshold {
			cfg.prune_char_threshold = v;
		}
		if let Some(v) = raw.compress_assistant_prose {
			cfg.compress_assistant_prose = v;
		}
		if let Some(v) = raw.compact_rollup {
			cfg.compact_rollup = v;
		}
		Ok(cfg.sanitized())
	}
}

/// Process-wide, lock-protected runtime configuration for compaction.
pub struct CompactionRuntime(pub RwLock<CompactionConfig>);

/// Global compaction configuration installed from `.env.toml` at startup.
pub static GLOBAL_COMPACTION: LazyLock<CompactionRuntime> =
	LazyLock::new(|| CompactionRuntime(RwLock::new(CompactionConfig::default())));

impl CompactionRuntime {
	fn read(&self) -> CompactionConfig {
		self.0
			.read()
			.unwrap_or_else(|poisoned| poisoned.into_inner())
			.clone()
	}

	/// Copy the current configuration.
	pub fn snapshot(&self) -> CompactionConfig {
		self.read()
	}

	/// Install a new configuration, keeping all numeric knobs sanitized.
	pub fn replace(&self, cfg: CompactionConfig) {
		*self
			.0
			.write()
			.unwrap_or_else(|poisoned| poisoned.into_inner()) = cfg.sanitized();
	}

	/// Switch to a preset and return the resulting configuration.
	pub fn set_mode(&self, mode: CompactionMode) -> CompactionConfig {
		let cfg = CompactionConfig::for_mode(mode).sanitized();
		self.replace(cfg.clone());
		cfg
	}

	/// Mutate the live configuration and return the sanitized result.
	pub fn update<F: FnOnce(&mut CompactionConfig)>(&self, f: F) -> CompactionConfig {
		let mut guard = self
			.0
			.write()
			.unwrap_or_else(|poisoned| poisoned.into_inner());
		let mut cfg = guard.clone();
		f(&mut cfg);
		let cfg = cfg.sanitized();
		*guard = cfg.clone();
		cfg
	}
}

/// Fine-grained options for a single pruning pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PruneOptions {
	pub keep_recent_tool_turns: usize,
	pub char_threshold: usize,
	pub tombstone_style: TombstoneStyle,
	pub prune_extra_tool_args: bool,
	pub compress_assistant_prose: bool,
	pub assistant_prose_threshold: usize,
	pub keep_recent_assistant_turns: usize,
}

impl Default for PruneOptions {
	fn default() -> Self {
		Self::standard(DEFAULT_KEEP_TOOL_TURNS)
	}
}

impl PruneOptions {
	/// Legacy-compatible options used by the original pruning functions.
	pub fn standard(keep_recent_tool_turns: usize) -> Self {
		Self {
			keep_recent_tool_turns,
			char_threshold: PRUNE_CHAR_THRESHOLD,
			tombstone_style: TombstoneStyle::Standard,
			prune_extra_tool_args: false,
			compress_assistant_prose: false,
			assistant_prose_threshold: 600,
			keep_recent_assistant_turns: 2,
		}
	}

	/// Derive pass options from a resolved [`CompactionConfig`].
	pub fn from_config(cfg: &CompactionConfig) -> Self {
		Self {
			keep_recent_tool_turns: cfg.keep_tool_turns,
			char_threshold: cfg.prune_char_threshold,
			tombstone_style: match cfg.mode {
				CompactionMode::Ultra => TombstoneStyle::Minimal,
				CompactionMode::Aggressive => TombstoneStyle::Compact,
				_ => TombstoneStyle::Standard,
			},
			prune_extra_tool_args: matches!(
				cfg.mode,
				CompactionMode::Aggressive | CompactionMode::Ultra
			) || cfg.prune_char_threshold <= 150,
			compress_assistant_prose: cfg.compress_assistant_prose,
			assistant_prose_threshold: if cfg.mode == CompactionMode::Ultra {
				260
			} else {
				560
			},
			keep_recent_assistant_turns: if cfg.mode == CompactionMode::Ultra {
				1
			} else {
				2
			},
		}
	}

	/// Derive pass options directly from a preset.
	pub fn for_mode(mode: CompactionMode) -> Self {
		Self::from_config(&CompactionConfig::for_mode(mode))
	}
}
