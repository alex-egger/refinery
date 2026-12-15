//! What a game asked to run on the model on this machine may reach, and what it may not.
//!
//! The claim under test is narrow and checkable: a leaf of such a game is answered by the
//! server on this machine, it is mounted without the tools that fetch from the network, and a
//! leaf that names a hosted model is refused before anything is sent. The stand-in server
//! below answers one address; a request that went anywhere else would never reach it, and the
//! refusal test shows that nothing is sent at all.

use std::borrow::Cow;
use std::time::Duration;

use rig::tool::RegisteredTool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

use crate::briefing::SIDE_TOOLS;
use crate::engine::side::{EndTool, RealRunner, SideRun, SideRunner, leaf_model, tools_for};
use crate::tools::{MakeMove, MoveSlot};
use refinery_base::ModelSpec;
use refinery_base::dotenv::{CompletionRoute, Env, Provider};

/// A session with a key, as a game that may leave this machine is played.
fn hosted() -> Env {
	Env::from_toml_str(
		"personal = \"sk-test\"\nprovider = \"compatible\"\nor_url = \"https://gateway.example/v1\"\n\
		 model = \"kimi\"\n",
	)
	.expect("a hosted configuration")
}

/// A configuration that answers from the server standing at `address`, and nowhere else.
fn local_at(address: &str) -> Env {
	Env {
		api_key: String::new(),
		base_url: address.to_string(),
		provider: Provider::Local,
		route: Some(CompletionRoute::Chat),
		model: ModelSpec::Local,
		..hosted()
	}
}

/// A side's leaf, as the machine would run it.
fn a_side_leaf(model: Option<ModelSpec>) -> (MoveSlot, SideRun) {
	let slot = MoveSlot::new();
	let tool = RegisteredTool::from_tool(MakeMove { slot: slot.clone() });
	let run = SideRun::leaf(
		Cow::Borrowed("blue"),
		"You are Bluefleet in a matrix game. You end your run by calling make_move."
			.to_string(),
		"The situation: a strait and a convoy. It is turn 1. File your move.".to_string(),
		EndTool::Move { tool },
	)
	.with_model(model);
	(slot, run)
}

/// What the stand-in server answers with: a model that says something and files no move.
const ANSWER: &str = r#"{"id":"chatcmpl-1","object":"chat.completion","created":0,"model":"default","choices":[{"index":0,"message":{"role":"assistant","content":"I hold."},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;

/// One request: its head, and a body as long as the head says it is.
async fn read_request(stream: &mut TcpStream) -> String {
	let mut seen = Vec::new();
	let mut buffer = [0u8; 8 * 1024];
	loop {
		let read = match stream.read(&mut buffer).await {
			Ok(0) | Err(_) => break,
			Ok(read) => read,
		};
		seen.extend_from_slice(&buffer[..read]);
		let text = String::from_utf8_lossy(&seen);
		let Some((head, body)) = text.split_once("\r\n\r\n") else {
			continue;
		};
		let wanted = head
			.lines()
			.filter_map(|line| line.split_once(':'))
			.find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
			.and_then(|(_, value)| value.trim().parse::<usize>().ok())
			.unwrap_or(0);
		if body.len() >= wanted {
			break;
		}
	}
	String::from_utf8_lossy(&seen).into_owned()
}

/// A stand-in for the server on this machine: it answers every connection, and reports the
/// first request it was asked.
async fn serve(listener: TcpListener, asked: oneshot::Sender<String>) {
	let mut asked = Some(asked);
	while let Ok((mut stream, _)) = listener.accept().await {
		let request = read_request(&mut stream).await;
		let streamed = request.contains("\"stream\":true");
		let (content_type, payload) = if streamed {
			(
				"text/event-stream",
				format!("data: {ANSWER}\n\ndata: [DONE]\n\n"),
			)
		} else {
			("application/json", ANSWER.to_string())
		};
		let response = format!(
			"HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\
			 Connection: close\r\n\r\n{payload}",
			payload.len()
		);
		let _ = stream.write_all(response.as_bytes()).await;
		let _ = stream.shutdown().await;
		if let Some(sender) = asked.take() {
			let _ = sender.send(request);
		}
	}
}

#[tokio::test]
async fn a_leaf_of_a_local_game_is_answered_by_the_server_on_this_machine() {
	let listener = TcpListener::bind("127.0.0.1:0")
		.await
		.expect("a port on this machine");
	let address = listener.local_addr().expect("the address it bound");
	let (asked_tx, asked_rx) = oneshot::channel();
	let server = tokio::spawn(serve(listener, asked_tx));

	let env = local_at(&format!("http://{address}/v1"));
	assert!(
		env.api_key.is_empty(),
		"a local game carries no key to send"
	);
	let (slot, run) = a_side_leaf(None);
	let outcome = RealRunner { env }.run_side(run).await;

	let asked = asked_rx
		.await
		.expect("the leaf reached the server on this machine");
	server.abort();
	assert!(
		asked.starts_with("POST ") && asked.contains("/chat/completions"),
		"{asked}"
	);
	// The stand-in model files no move, so the run leaves the table saying so.
	assert!(slot.take().is_none(), "the stand-in model filed no move");
	assert!(outcome.spend.tokens > 0 || !outcome.note.is_empty());
}

#[tokio::test]
async fn a_leaf_naming_a_hosted_model_makes_no_request_inside_a_local_game() {
	let listener = TcpListener::bind("127.0.0.1:0")
		.await
		.expect("a port on this machine");
	let address = listener.local_addr().expect("the address it bound");
	let env = local_at(&format!("http://{address}/v1"));

	let (slot, run) = a_side_leaf(Some(ModelSpec::Cheap));
	let outcome = RealRunner { env }.run_side(run).await;

	// Nothing was sent: the server on this machine was never asked, so no hosted address was
	// given the chance to answer either.
	assert!(
		tokio::time::timeout(Duration::from_millis(250), listener.accept())
			.await
			.is_err(),
		"a refused leaf must make no request"
	);
	assert!(slot.take().is_none());
	assert!(
		outcome.note.contains("model on this machine"),
		"{}",
		outcome.note
	);
	assert_eq!(outcome.spend, Default::default());
}

#[test]
fn a_local_game_mounts_no_tool_that_fetches() {
	let tools: Vec<Cow<'static, str>> =
		SIDE_TOOLS.iter().map(|name| Cow::Borrowed(*name)).collect();
	let local = tools_for(&local_at("http://127.0.0.1:18421/v1"), tools.clone());
	for name in ["web_search", "web_fetch"] {
		assert!(
			!local.iter().any(|tool| tool.as_ref() == name),
			"{name} was mounted on a game that must not leave this machine"
		);
	}
	// What reads the sources already kept here stays.
	for name in ["source_search", "source_open", "library_search"] {
		assert!(
			local.iter().any(|tool| tool.as_ref() == name),
			"{name} was taken away"
		);
	}
	// A game on a provider keeps every tool a side has.
	assert_eq!(tools_for(&hosted(), tools).len(), SIDE_TOOLS.len());
}

#[test]
fn a_local_game_refuses_a_leaf_that_names_a_hosted_model() {
	let env = local_at("http://127.0.0.1:18421/v1");
	let refused = leaf_model(Some(ModelSpec::Cheap), &env).expect_err("a hosted model");
	// The refusal names the model as it would have been sent: the provider id behind the alias.
	assert!(
		refused.to_string().contains("tencent/hy4-flash"),
		"{refused}"
	);
	assert_eq!(
		leaf_model(Some(ModelSpec::Local), &env).expect("the machine's own model"),
		Some(ModelSpec::Local)
	);
	assert_eq!(
		leaf_model(None, &env).expect("the game's own model"),
		Some(ModelSpec::Local)
	);
	// A game on a provider takes a side's model as it always did.
	assert_eq!(
		leaf_model(Some(ModelSpec::Cheap), &hosted()).expect("a hosted model"),
		Some(ModelSpec::Cheap)
	);
	// A game answered anywhere else refuses the model on this machine: nothing there serves it,
	// and a side recorded as having run on it would never have reached it.
	let refused =
		leaf_model(Some(ModelSpec::Local), &hosted()).expect_err("the machine's model");
	assert!(
		refused.to_string().contains("lfm2.5-1.2b-instruct"),
		"{refused}"
	);
}
