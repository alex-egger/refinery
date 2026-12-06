//! Strongly-typed model presets (`ModelSpec`), client construction, and token/cost accounting.

use std::borrow::Cow;

#[cfg(test)]
pub(crate) use refinery_base::{ANTHROPIC_DEFAULT_MODEL, OPENAI_DEFAULT_MODEL};
pub(crate) use refinery_base::{
	ANTHROPIC_MODELS, CHEAP_MODEL, DEFAULT_MODEL, GLM_5_3, LOCAL_MODEL, ModelSpec,
	OPENAI_MODELS, TurnUsageSummary,
};
use rig::{
	Agent, AgentBuilder, DynModel,
	operation::Completion,
	providers::{
		anthropic::AnthropicConfig,
		openai::{OpenAIConfig, Route},
	},
	tool::server::ToolServerHandle,
};

use crate::loop_v1::{
	budget::{BudgetEnforcementHook, ENGINE_HARD_MAX_TURNS},
	dotenv::{Env, Provider},
	local,
	memory::LedgerHook,
	tools::permissions::PermissionHook,
};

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
		.add_hook(
			PermissionHook::new(tool_server).with_line("image_gen", |args| {
				crate::loop_v1::image::approval("image_gen", args)
			}),
		)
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
/// `agent` is the label the ledger records its calls under: a role's name, or a side's own in a
/// game, so `/usage` reads `blue` and not `side-1`.
pub fn build_agent_with_hook<H>(
	env: &Env,
	model_spec: &ModelSpec,
	system_prompt: &str,
	tool_server: ToolServerHandle,
	engine_max_turns: usize,
	agent: impl Into<Cow<'static, str>>,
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
