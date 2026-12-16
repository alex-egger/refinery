//! Strongly-typed model presets (`ModelSpec`), client construction, and token/cost accounting.

use std::{borrow::Cow, time::Duration};

use refinery_base::ModelSpec;
use rig::{
	Agent, AgentBuilder, DynModel,
	http_client::ReqwestClient,
	operation::Completion,
	providers::{
		anthropic::AnthropicConfig,
		openai::{OpenAIConfig, Route},
	},
	tool::server::ToolServerHandle,
};

use crate::local;
use refinery_base::dotenv::{CompletionRoute, Env, Provider};
use refinery_memory::LedgerHook;

/// How long a connection to a model may take to open.
const CONNECT: Duration = Duration::from_secs(30);

/// The model the agent talks to, on the API its key unlocks.
pub fn client(env: &Env, model_spec: &ModelSpec) -> DynModel<Completion> {
	refinery_base::install_tls_provider();
	// How long a model may take to answer before its request is given up as hung.
	let wait = env.reply_limit();
	// An empty base URL leaves the provider's own address in place.
	match env.provider {
		Provider::Anthropic => {
			let config = AnthropicConfig::new(&env.api_key);
			let config = if env.base_url.is_empty() {
				config
			} else {
				config.with_base_url(&env.base_url)
			};
			config
				.connect(transport(wait))
				.completion(model_spec.as_str())
				.erase()
		}
		Provider::OpenAi | Provider::Compatible => openai_config(env)
			.connect(transport(wait))
			.completion(model_spec.as_str())
			.erase(),
		// The server on this machine is talked to on chat completions: it is the one route on
		// which the small model comes back from a tool call. It serves one model, whatever a
		// subagent's role asked for, and needs no key.
		Provider::Local => OpenAIConfig::new("local")
			.with_base_url(&env.base_url)
			.with_route(Route::Chat)
			.connect(local::http_client(wait))
			.completion(local::wire_model_id())
			.erase(),
	}
}

/// The client's configuration for an OpenAI-shaped provider. One whose own key was found
/// (`GROQ_API_KEY`) is spoken to as the dialect rig knows it by, which says what its
/// address is when none is named, which endpoint it leads with, and what its requests look
/// like; anything else is spoken to as OpenAI is, at the address named.
pub(crate) fn openai_config(env: &Env) -> OpenAIConfig {
	// An empty base URL leaves the provider's own address in place.
	let config = match env.dialect {
		Some(dialect) => OpenAIConfig::with_key(dialect, &env.api_key),
		None => OpenAIConfig::new(&env.api_key),
	};
	let config = if env.base_url.is_empty() {
		config
	} else {
		config.with_base_url(&env.base_url)
	};
	match completion_route(env) {
		Some(route) => config.with_route(route),
		None => config,
	}
}

/// The HTTP client a model is talked to through. The one rig shares has no deadline at all, and
/// on its side a reply that is not streamed is never timed, so a connection that never opened
/// and a reply that never came held a worker for good. Here a connection has [`CONNECT`] to
/// open, and a reply has `wait` to send its next bytes, which for one that is not streamed is
/// the whole of it. On a host whose root certificates keep the client from being built, the one
/// rig shares is used, as it was before.
pub(crate) fn transport(wait: Option<Duration>) -> ReqwestClient {
	let builder = reqwest::Client::builder()
		// rig follows a redirect itself, and leaves out what a hop to another origin must not
		// carry. reqwest is told to stand back, as it is in rig's own client.
		.redirect(reqwest::redirect::Policy::none())
		.connect_timeout(CONNECT);
	let built = match wait {
		Some(wait) => builder.read_timeout(wait).build(),
		None => builder.build(),
	};
	built.map_or_else(|_| ReqwestClient::default(), ReqwestClient::from)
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

/// An agent under construction with its model, prompt and tools, set the way its provider needs.
pub fn builder(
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

/// What a run is recorded as in the ledger: the label its calls and its attempt are filed
/// under, and the kind of run it was.
///
/// The two travel together because a reader of the attempts asks one question of them —
/// what was tried, and how — and an attempt with only half the answer is not worth much.
pub struct RunKind {
	/// `root`, or the label of the worker it rode on: a role, or a side's own name in a game.
	pub agent: Cow<'static, str>,
	/// `root`, `worker`, or `briefed`.
	pub kind: &'static str,
}

impl RunKind {
	/// The root session's own runs.
	pub fn root() -> Self {
		Self {
			agent: Cow::Borrowed("root"),
			kind: "root",
		}
	}

	/// A delegated worker, filed under the role it runs as, so `/usage` reads `blue` and not
	/// `side-1`.
	pub fn worker(agent: impl Into<Cow<'static, str>>) -> Self {
		Self {
			agent: agent.into(),
			kind: "worker",
		}
	}

	/// A briefed run, filed under the brief's own label.
	pub fn briefed(agent: impl Into<Cow<'static, str>>) -> Self {
		Self {
			agent: agent.into(),
			kind: "briefed",
		}
	}
}

/// Construct a configured subagent [`rig::Agent`] with an explicit turn limit and lifecycle hook.
/// `run` is what the ledger records it as, as [`RunKind`] names it.
pub fn build_agent_with_hook<H>(
	env: &Env,
	model_spec: &ModelSpec,
	system_prompt: &str,
	tool_server: ToolServerHandle,
	engine_max_turns: usize,
	run: RunKind,
	hook: H,
) -> Agent
where
	H: rig::agent::AgentHook + 'static,
{
	let model = client(env, model_spec);

	builder(env, model, system_prompt, tool_server)
		.default_max_turns(engine_max_turns)
		.add_hook(hook)
		.add_hook(LedgerHook::with_kind(run.agent, run.kind, model_spec))
		.build()
}

#[cfg(test)]
mod tests {
	use std::io::Write as _;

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

	#[test]
	fn a_provider_whose_own_key_was_found_is_spoken_to_as_its_dialect() {
		use rig::providers::openai::wire as dialects;
		use rig::providers::xai::DIALECT as XAI;

		let base = Env::from_toml_str(
			"personal = \"k\"\nprovider = \"compatible\"\nor_url = \"https://named.test/v1\"",
		)
		.expect("a minimal configuration");
		assert_eq!(base.dialect, None, "a file's key brings no dialect");

		// On the dialect's address, and on the endpoint the dialect leads with: xAI's is
		// Responses, and every other provider's here is Chat Completions.
		let providers = [
			(&dialects::OPENROUTER, Route::Chat),
			(&dialects::DEEPSEEK, Route::Chat),
			(&dialects::GROQ, Route::Chat),
			(&dialects::MINIMAX, Route::Chat),
			(&dialects::MISTRAL, Route::Chat),
			(&dialects::MOONSHOT, Route::Chat),
			(&dialects::TOGETHER, Route::Chat),
			(&XAI, Route::Responses),
			(&dialects::ZAI, Route::Chat),
		];
		for (dialect, leads_with) in providers {
			let env = Env {
				base_url: dialect.base_url.to_string(),
				dialect: Some(dialect),
				..base.clone()
			};
			let config = openai_config(&env);
			assert_eq!(config.dialect, *dialect, "{}", dialect.name);
			assert_eq!(config.base_url, dialect.base_url, "{}", dialect.name);
			assert_eq!(config.completion_route(), leads_with, "{}", dialect.name);
		}
		// Without a dialect it is OpenAI's, at the address named.
		let config = openai_config(&base);
		assert_eq!(config.dialect, dialects::OPENAI);
		assert_eq!(config.base_url, "https://named.test/v1");

		// A word in the configuration, and an address on this machine, stand over the dialect.
		let mut env = Env {
			dialect: Some(&dialects::GROQ),
			..base.clone()
		};
		assert_eq!(
			openai_config(&env).completion_route(),
			Route::Chat,
			"the address named is used, and it is the provider's own"
		);
		env.route = Some(CompletionRoute::Responses);
		assert_eq!(openai_config(&env).completion_route(), Route::Responses);
		env.route = None;
		env.base_url = "http://127.0.0.1:8000/v1".to_string();
		let config = openai_config(&env);
		assert_eq!(config.completion_route(), Route::Chat);
		assert_eq!(config.base_url, "http://127.0.0.1:8000/v1");
		assert_eq!(config.dialect, dialects::GROQ, "the dialect stays");
	}

	/// A server on this machine that takes a connection, and answers it `delay` later, or never
	/// when the delay is longer than any test here.
	fn server(delay: Duration) -> String {
		// One answer from a chat-completions endpoint, as an OpenAI-shaped server gives it.
		const ANSWER: &str = concat!(
			r#"{"id":"chatcmpl-1","object":"chat.completion","created":1700000000,"model":"m","#,
			r#""choices":[{"index":0,"message":{"role":"assistant","content":"fine"},"#,
			r#""finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"#,
			r#""total_tokens":2}}"#
		);
		let listener =
			std::net::TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
		let base = format!("http://{}/v1", listener.local_addr().expect("its address"));
		std::thread::spawn(move || {
			for stream in listener.incoming().flatten() {
				let mut stream = stream;
				let mut request = [0; 4096];
				let _ = std::io::Read::read(&mut stream, &mut request);
				std::thread::sleep(delay);
				let _ = write!(
					stream,
					"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
					 Content-Length: {}\r\nConnection: close\r\n\r\n{ANSWER}",
					ANSWER.len()
				);
			}
		});
		base
	}

	/// A session whose model is the server at `base`, which has `reply_timeout` seconds to come
	/// back with a reply.
	fn asking(base: &str, reply_timeout: u64) -> Env {
		Env::from_toml_str(&format!(
			"personal = \"not-a-key\"\nprovider = \"compatible\"\nor_url = \"{base}\"\n\
			 reply_timeout = {reply_timeout}"
		))
		.expect("a configuration")
	}

	/// What the model at `base` says when it is asked, or that it did not answer in twenty
	/// seconds, which no test here waits longer than.
	async fn asked(base: &str, reply_timeout: u64) -> Result<String, String> {
		let env = asking(base, reply_timeout);
		let agent = AgentBuilder::new(client(&env, &env.model))
			.preamble("short".to_string())
			.build();
		match tokio::time::timeout(
			Duration::from_secs(20),
			agent.prompt("why is the gate red"),
		)
		.await
		{
			Err(_) => Err("still waiting after twenty seconds".to_string()),
			Ok(Ok(answer)) => Ok(answer.output().to_string()),
			Ok(Err(error)) => Err(error.to_string()),
		}
	}

	#[tokio::test]
	async fn a_reply_that_never_comes_is_given_up() {
		// The client rig shares, which this one stands in for, waits for good. rig's sentence for
		// a request given up is its sentence for a connection that was refused.
		let error = asked(&server(Duration::from_secs(600)), 1).await;
		let error = error.expect_err("a server that never answers gets no answer");
		assert!(error.contains("error sending request"), "{error}");
	}

	#[tokio::test]
	async fn a_slow_reply_is_had_while_it_is_within_the_limit() {
		let said = asked(&server(Duration::from_secs(2)), 30).await;
		assert_eq!(said.expect("a slow server still answers"), "fine");
		let error = asked(&server(Duration::from_secs(2)), 1).await;
		assert!(
			error
				.expect_err("too slow for this limit")
				.contains("error sending request")
		);
	}
}
