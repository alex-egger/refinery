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

use crate::{
	budget::{BudgetEnforcementHook, ENGINE_HARD_MAX_TURNS},
	dotenv::{CompletionRoute, Env, Provider},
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
			let config = match completion_route(env) {
				Some(route) => config.with_route(route),
				None => config,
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

/// Which completion endpoint an OpenAI-shaped provider is talked to on, when the choice is not
/// the dialect's own. The configuration names one outright; without a word, a server on this
/// machine is talked to on chat completions — the one endpoint every OpenAI-shaped server
/// serves — and a hosted gateway is left on the endpoint its API leads with.
fn completion_route(env: &Env) -> Option<Route> {
	match env.route {
		Some(CompletionRoute::Chat) => Some(Route::Chat),
		Some(CompletionRoute::Responses) => Some(Route::Responses),
		None if on_this_machine(&env.base_url) => Some(Route::Chat),
		None => None,
	}
}

/// Whether `base_url` names a server on this machine: `localhost`, the loopback block, or a
/// wildcard address. No hosted gateway answers there, so the address alone is enough to say the
/// server is a bare one, which speaks chat completions and may not speak anything else.
fn on_this_machine(base_url: &str) -> bool {
	let rest = base_url
		.split_once("://")
		.map(|(_, rest)| rest)
		.unwrap_or(base_url);
	let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
	let host = authority
		.rsplit_once('@')
		.map(|(_, host)| host)
		.unwrap_or(authority);
	let host = if let Some(inside) = host.strip_prefix('[') {
		inside
			.split_once(']')
			.map(|(host, _)| host)
			.unwrap_or(inside)
	} else {
		host.rsplit_once(':').map(|(host, _)| host).unwrap_or(host)
	};
	let host = host.trim_end_matches('.');
	if host == "localhost" || host == "::1" || host == "0.0.0.0" {
		return true;
	}
	// The loopback block, and nothing that merely starts with its first octet: a name like
	// `127.0.0.1.example.com` is somebody else's host.
	let octets: Vec<&str> = host.split('.').collect();
	octets.len() == 4
		&& octets[0] == "127"
		&& octets.iter().all(|octet| {
			!octet.is_empty() && octet.chars().all(|digit| digit.is_ascii_digit())
		})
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
				crate::image::approval("image_gen", args)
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

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_server_on_this_machine_is_talked_to_on_chat_completions() {
		for base in [
			"http://127.0.0.1:8000/v1",
			"http://localhost:8080/v1",
			"http://[::1]:8000/v1",
			"http://127.0.0.1/v1",
			"http://user:pw@127.0.0.1:8000/v1",
			"http://127.0.0.2:8000/v1",
		] {
			assert!(on_this_machine(base), "{base}");
		}
		for base in [
			"https://openrouter.ai/api/v1",
			"https://api.openai.com/v1",
			"https://127.0.0.1.example.com/v1",
			"",
		] {
			assert!(!on_this_machine(base), "{base}");
		}
	}

	#[test]
	fn the_configuration_names_the_route_and_the_address_only_guesses_at_it() {
		let mut env = Env::from_toml_str(
			"personal = \"local\"\nor_url = \"https://openrouter.ai/api/v1\"",
		)
		.expect("a minimal configuration");
		assert_eq!(
			completion_route(&env),
			None,
			"a hosted gateway keeps the endpoint its API leads with"
		);
		env.base_url = "http://127.0.0.1:8000/v1".to_string();
		assert_eq!(completion_route(&env), Some(Route::Chat));
		env.route = Some(CompletionRoute::Responses);
		assert_eq!(
			completion_route(&env),
			Some(Route::Responses),
			"a word in the configuration wins over the address"
		);
	}
}
