//! The model presets: the well-known models, their aliases, and what a config's `model` reads.

use std::{fmt, str::FromStr};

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
}

impl fmt::Display for ModelSpec {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.as_str())
	}
}

impl FromStr for ModelSpec {
	type Err = String;

	fn from_str(raw: &str) -> Result<Self, Self::Err> {
		let trimmed = raw.trim();
		if trimmed.is_empty() {
			return Err("model identifier must not be empty".to_string());
		}
		match trimmed.to_ascii_lowercase().as_str() {
			"flash" | "gemini-flash" | "google/gemini-3.8-flash" => Err(
				"the Gemini Flash preset ('flash') was removed; use 'kimi', 'glm', or 'cheap'"
					.to_string(),
			),
			"default" => Ok(Self::Kimi),
			"carbon" | "google/gemini-4-carbon" => {
				Err("the Carbon preset was removed; use 'kimi', 'glm', or 'cheap'".to_string())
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
mod tests {
	use super::*;

	#[test]
	fn model_spec_serde_and_from_str_roundtrip() {
		let kimi = ModelSpec::default();
		assert_eq!(kimi, ModelSpec::Kimi);
		assert_eq!(kimi.as_str(), DEFAULT_MODEL);
		assert_eq!("default".parse::<ModelSpec>().unwrap(), ModelSpec::Kimi);
		for removed in [
			"carbon",
			"google/gemini-4-carbon",
			"flash",
			"gemini-flash",
			"google/gemini-3.8-flash",
		] {
			let error = removed.parse::<ModelSpec>().unwrap_err();
			assert!(error.contains("removed"), "{error}");
			assert!(error.contains("kimi"), "{error}");
		}

		let cheap: ModelSpec = "cheap".parse().unwrap();
		assert_eq!(cheap, ModelSpec::Cheap);
		assert_eq!(cheap.as_str(), CHEAP_MODEL);

		let custom: ModelSpec = serde_json::from_str("\"anthropic/claude-sonnet-4\"").unwrap();
		assert_eq!(
			serde_json::to_string(&custom).unwrap(),
			"\"anthropic/claude-sonnet-4\""
		);
	}

	#[test]
	fn model_spec_parses_full_ids_and_selective_aliases() {
		for alias in ["glm", "glm-5.3", "glm_5_3", "GLM", GLM_5_3] {
			let spec: ModelSpec = alias.parse().unwrap();
			assert_eq!(spec, ModelSpec::Glm, "alias {alias}");
			assert_eq!(spec.as_str(), GLM_5_3);
		}
		for alias in ["kimi", "kimi-k31", "kimi-k3.1-pro", "KIMI_K31", KIMI_K31] {
			let spec: ModelSpec = alias.parse().unwrap();
			assert_eq!(spec, ModelSpec::Kimi, "alias {alias}");
			assert_eq!(spec.as_str(), KIMI_K31);
		}

		let full_hy4: ModelSpec = HY4.parse().unwrap();
		assert_eq!(full_hy4, ModelSpec::Hy4);
		assert_eq!(full_hy4.as_str(), HY4);

		// The pre-existing bare alias still resolves to the cheap flash preset.
		for alias in ["hy4", "HY4", "cheap", "mini", CHEAP_MODEL] {
			assert_eq!(
				alias.parse::<ModelSpec>().unwrap(),
				ModelSpec::Cheap,
				"alias {alias}"
			);
		}

		for alias in ["local", "Liquid", "lfm2.5-1.2b-instruct", LOCAL_MODEL] {
			assert_eq!(
				alias.parse::<ModelSpec>().unwrap(),
				ModelSpec::Local,
				"{alias}"
			);
		}
		assert_eq!(ModelSpec::Local.as_str(), LOCAL_MODEL);

		// Every preset round-trips through its documented full provider ID.
		for spec in [
			ModelSpec::Glm,
			ModelSpec::Kimi,
			ModelSpec::Hy4,
			ModelSpec::Local,
		] {
			let json = serde_json::to_string(&spec).unwrap();
			assert_eq!(serde_json::from_str::<ModelSpec>(&json).unwrap(), spec);
		}
	}
}
