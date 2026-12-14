//! The model presets: the well-known models, their aliases, and what a config's `model` reads.

use std::{fmt, str::FromStr};

use crate::Error;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// Models worth switching between on OpenAI's own API, cheapest first.
pub const OPENAI_MODELS: [&str; 3] = ["gpt-5.4-mini", "gpt-5.4", "gpt-5.6"];
/// Models worth switching between on Anthropic's own API, cheapest first.
pub const ANTHROPIC_MODELS: [&str; 3] =
	["claude-haiku-4-5", "claude-sonnet-4-6", "claude-sonnet-5-5"];
/// The model used with an OpenAI key when nothing names one.
pub const OPENAI_DEFAULT_MODEL: &str = OPENAI_MODELS[0];
/// The model used with an Anthropic key when nothing names one.
pub const ANTHROPIC_DEFAULT_MODEL: &str = ANTHROPIC_MODELS[0];

/// Default orchestrator model preset (`kimi`).
pub const DEFAULT_MODEL: &str = KIMI_K31;
/// Low-cost lightweight model preset (`cheap`).
pub const CHEAP_MODEL: &str = "tencent/hy4-flash";

/// Full provider ID for the GLM 5.3 preset (selectable as `glm`).
pub const GLM_5_3: &str = "z-ai/glm-5.3";
/// Full provider ID for the Kimi K3.1 Pro preset (selectable as `kimi`).
pub const KIMI_K31: &str = "moonshotai/kimi-k3.1-pro";
/// Full provider ID for the HY4 preset; the bare `hy4` alias intentionally selects Cheap.
pub const HY4: &str = "tencent/hy4";
/// What the model on this machine is called: Liquid's LFM2.5-1.2B-Instruct on mistral.rs, the
/// server that needs no key. The name the server itself takes is `lfm2.5-1.2b-instruct`.
pub const LOCAL_MODEL: &str = "lfm2.5-1.2b-instruct";

/// Strongly-typed model selector supporting named presets and arbitrary provider model IDs.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum ModelSpec {
	Cheap,
	/// Full ID `z-ai/glm-5.3` (alias `glm`).
	Glm,
	/// Full ID `moonshotai/kimi-k3.1-pro` (alias `kimi`); the default orchestrator.
	#[default]
	Kimi,
	/// Full ID `tencent/hy4`; the bare `hy4` alias intentionally stays Cheap.
	Hy4,
	/// The model on this machine, used when no provider key is configured.
	Local,
	Custom(String),
}

impl ModelSpec {
	/// Provider-facing model identifier string.
	pub fn as_str(&self) -> &str {
		match self {
			Self::Cheap => CHEAP_MODEL,
			Self::Glm => GLM_5_3,
			Self::Kimi => KIMI_K31,
			Self::Hy4 => HY4,
			Self::Local => LOCAL_MODEL,
			Self::Custom(id) => id.as_str(),
		}
	}

	/// Whether this model runs somewhere else and its calls are billed there: every model but
	/// the one on this machine. A hosted model that reports no cost for a call is saying
	/// nothing, which is worth a warning; the local one reports no cost because nobody
	/// charges for it.
	pub fn is_hosted(&self) -> bool {
		!matches!(self, Self::Local)
	}
}

impl fmt::Display for ModelSpec {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.as_str())
	}
}

impl FromStr for ModelSpec {
	type Err = Error;

	fn from_str(raw: &str) -> Result<Self, Self::Err> {
		let trimmed = raw.trim();
		if trimmed.is_empty() {
			return Err("model identifier must not be empty".into());
		}
		match trimmed.to_ascii_lowercase().as_str() {
			"flash" | "gemini-flash" | "google/gemini-3.8-flash" => Err(
				"the Gemini Flash preset ('flash') was removed; use 'kimi', 'glm', or 'cheap'"
					.into(),
			),
			"default" => Ok(Self::Kimi),
			"carbon" | "google/gemini-4-carbon" => {
				Err("the Carbon preset was removed; use 'kimi', 'glm', or 'cheap'".into())
			}
			"cheap" | "hy4" | "mini" | "tencent/hy4-flash" => Ok(Self::Cheap),
			"glm" | "glm-5.3" | "glm_5_3" | GLM_5_3 => Ok(Self::Glm),
			"kimi" | "kimi-k31" | "kimi_k31" | "kimi-k3.1-pro" | KIMI_K31 => Ok(Self::Kimi),
			HY4 => Ok(Self::Hy4),
			"local" | "liquid" | "lfm2.5-1.2b" | "lfm2.5-1.2b-instruct" => Ok(Self::Local),
			_ => Ok(Self::Custom(trimmed.to_string())),
		}
	}
}

impl Serialize for ModelSpec {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.serialize_str(self.as_str())
	}
}

impl<'de> Deserialize<'de> for ModelSpec {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		let s = String::deserialize(deserializer)?;
		s.parse().map_err(de::Error::custom)
	}
}

#[cfg(test)]
mod tests;
