//! Strongly-typed model presets (`ModelSpec`), client construction, and token/cost accounting.

use std::{fmt, str::FromStr};

use rig::{
	Agent, AgentBuilder, DynModel,
	completion::Usage,
	operation::Completion,
	providers::{
		anthropic::AnthropicConfig,
		openai::{OpenAIConfig, Route},
	},
	tool::server::ToolServerHandle,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::loop_v1::{
	budget::{BudgetEnforcementHook, ENGINE_HARD_MAX_TURNS},
	dotenv::{Env, Provider},
	local,
	memory::LedgerHook,
	tools::permissions::PermissionHook,
};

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
/// What the model on this machine is called: Liquid's LFM2.5-1.2B-Instruct on mistral.rs
/// ([`crate::loop_v1::local`]). The name the server itself takes is [`local::wire_model_id`].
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

/// The model the agent talks to, on the API its key unlocks.
fn client(env: &Env, model_spec: &ModelSpec) -> DynModel<Completion> {
	crate::install_tls_provider();
	// An empty base URL leaves the provider's own address in place.
	match env.provider {
		Provider::Anthropic => {
			let config = AnthropicConfig::new(&env.api_key);
			let config = if env.base_url.is_empty() {
				config
			} else {
				config.with_base_url(&env.base_url)
			};
			config.client().completion(model_spec.as_str()).erase()
		}
		Provider::OpenAi | Provider::Compatible => {
			let config = OpenAIConfig::new(&env.api_key);
			let config = if env.base_url.is_empty() {
				config
			} else {
				config.with_base_url(&env.base_url)
			};
			config.client().completion(model_spec.as_str()).erase()
		}
		// The server on this machine is talked to on chat completions: it is the one route on
		// which the small model comes back from a tool call. It serves one model, whatever a
		// subagent's role asked for, and needs no key.
		Provider::Local => OpenAIConfig::new("local")
			.with_base_url(&env.base_url)
			.with_route(Route::Chat)
			.connect(local::http_client())
			.completion(local::wire_model_id())
			.erase(),
	}
}

/// Construct a configured orchestrator [`rig::Agent`] wired to active-session budget enforcement
/// and to the user's permissions, so that a tool call in this session asks before it runs.
pub fn build_agent(
	env: &Env,
	model_spec: &ModelSpec,
	system_prompt: &str,
	tool_server: ToolServerHandle,
) -> Agent {
	let model = client(env, model_spec);

	builder(env, model, system_prompt, tool_server.clone())
		.default_max_turns(ENGINE_HARD_MAX_TURNS)
		.add_hook(
			BudgetEnforcementHook::orchestrator_active_session_for_model(model_spec.clone()),
		)
		.add_hook(PermissionHook::new(tool_server))
		.add_hook(LedgerHook::new("root", model_spec))
		.build()
}

/// An agent under construction with its model, prompt and tools, set the way its provider needs.
fn builder(
	env: &Env,
	model: DynModel<Completion>,
	system_prompt: &str,
	tool_server: ToolServerHandle,
) -> AgentBuilder {
	let builder = AgentBuilder::new(model)
		.preamble(system_prompt.to_string())
		.tool_server_handle(tool_server);
	// The small model chooses its tools more surely when it does not sample.
	if env.provider == Provider::Local {
		builder.temperature(0.0)
	} else {
		builder
	}
}

/// Construct a configured subagent [`rig::Agent`] with an explicit turn limit and lifecycle hook.
/// `agent` is its role, which is what the ledger records its calls under.
pub fn build_agent_with_hook<H>(
	env: &Env,
	model_spec: &ModelSpec,
	system_prompt: &str,
	tool_server: ToolServerHandle,
	engine_max_turns: usize,
	agent: &'static str,
	hook: H,
) -> Agent
where
	H: rig::agent::AgentHook + 'static,
{
	let model = client(env, model_spec);

	builder(env, model, system_prompt, tool_server)
		.default_max_turns(engine_max_turns)
		.add_hook(hook)
		.add_hook(LedgerHook::new(agent, model_spec))
		.build()
}

/// Extracted token and USD spend metrics for a completed turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct TurnUsageSummary {
	pub input_tokens: Option<u64>,
	pub output_tokens: Option<u64>,
	pub reasoning_tokens: Option<u64>,
	pub total_tokens: Option<u64>,
	pub cached_tokens: Option<u64>,
	pub turn_cost: Option<f64>,
}

impl TurnUsageSummary {
	/// Extract usage counters and total cost from a [`rig::completion::Usage`] payload.
	pub fn from_usage(usage: &Usage) -> Self {
		let cached_tokens = serde_json::to_value(usage).ok().and_then(|val| {
			val.get("cached_tokens")
				.or_else(|| val.get("cache_read_input_tokens"))
				.or_else(|| {
					val.get("prompt_tokens_details")
						.and_then(|d| d.get("cached_tokens"))
				})
				.and_then(|v| v.as_u64())
		});
		Self {
			input_tokens: usage.input_tokens,
			output_tokens: usage.output_tokens,
			reasoning_tokens: usage.reasoning_tokens,
			total_tokens: usage.total_tokens,
			cached_tokens,
			turn_cost: usage.cost.as_ref().map(|c| c.total),
		}
	}

	#[allow(dead_code)]
	/// Percentage of prompt tokens served directly from the provider's prompt cache (0..=100).
	pub fn cache_hit_percent(&self) -> Option<u8> {
		let cached = self.cached_tokens?;
		let inp = self.input_tokens.unwrap_or(0);
		let total = cached + inp;
		if total > 0 {
			Some(((cached as f64 / total as f64) * 100.0).round() as u8)
		} else {
			None
		}
	}

	/// Add this turn's cost and token usage into running session totals.
	pub fn accumulate(&self, session_cost: &mut f64, session_tokens: &mut u64) {
		if let Some(c) = self.turn_cost {
			*session_cost += c;
		}
		if let Some(tot) = self.total_tokens {
			*session_tokens += tot;
		} else {
			*session_tokens +=
				self.input_tokens.unwrap_or(0) + self.output_tokens.unwrap_or(0);
		}
	}

	/// Add this turn's cost, total token usage, and cached token counters into running session totals.
	pub fn accumulate_full(
		&self,
		session_cost: &mut f64,
		session_tokens: &mut u64,
		session_cached_tokens: &mut u64,
	) {
		self.accumulate(session_cost, session_tokens);
		if let Some(c) = self.cached_tokens {
			*session_cached_tokens += c;
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn accumulate_prefers_total_tokens_and_falls_back_to_sum() {
		let mut cost = 0.0;
		let mut tokens = 0;

		let s1 = TurnUsageSummary {
			input_tokens: Some(100),
			output_tokens: Some(50),
			reasoning_tokens: Some(25),
			total_tokens: Some(175),
			turn_cost: Some(0.0125),
			cached_tokens: None,
		};
		s1.accumulate(&mut cost, &mut tokens);
		assert_eq!(tokens, 175);
		assert!((cost - 0.0125).abs() < 1e-9);

		let s2 = TurnUsageSummary {
			input_tokens: Some(40),
			output_tokens: Some(10),
			reasoning_tokens: None,
			total_tokens: None,
			turn_cost: None,
			cached_tokens: None,
		};
		s2.accumulate(&mut cost, &mut tokens);
		assert_eq!(tokens, 225);
		assert!((cost - 0.0125).abs() < 1e-9);
	}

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
