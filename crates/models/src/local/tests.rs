use super::*;

use refinery_base::local::{DEFAULT_PORT, DEFAULT_VISION_PORT};
use std::io::{Read, Write};

#[tokio::test]
async fn a_server_already_on_the_port_is_used_and_left_running() {
	let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
	let port = listener.local_addr().unwrap().port();
	let server = std::thread::spawn(move || answer_once(listener, "lfm2.5-1.2b-instruct"));
	let running = LocalServer::start_at(
		&format!("http://127.0.0.1:{port}/v1"),
		port,
		Served::File(Path::new("/nowhere/model.gguf")),
		"mistralrs.log",
	)
	.await
	.ok();
	let running = running.expect("a server was there");
	assert!(running.child.is_none());
	// What it says it serves is kept for the `model` field of a request.
	assert_eq!(running.serving, "lfm2.5-1.2b-instruct");
	server.join().unwrap();
}

/// Answer one `GET /v1/models` on `listener`, with the model named in `id`.
fn answer_once(listener: std::net::TcpListener, id: &'static str) {
	for stream in listener.incoming().take(1) {
		let mut stream = stream.unwrap();
		let mut request = [0_u8; 1024];
		let read = stream.read(&mut request).unwrap_or(0);
		assert!(request[..read].starts_with(b"GET /v1/models"));
		let body = format!(r#"{{"object":"list","data":[{{"id":"{id}"}}]}}"#);
		write!(
				stream,
				"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
				body.len()
			)
			.unwrap();
	}
}

#[tokio::test]
async fn nothing_on_the_port_answers_nothing() {
	// Port 0: no socket can listen on it. A port bound for its number and let go would be
	// lent, and in a parallel run another test's server can have taken it by the time this
	// one asks.
	let base = "http://127.0.0.1:0/v1";
	assert_eq!(probe(base).await, None);
	// With no server and nowhere to start one, starting says so instead of waiting.
	let nowhere = Path::new("/nonexistent-refinery");
	let error = LocalServer::start_engine(
		base,
		&nowhere.join("mistralrs"),
		nowhere.to_path_buf(),
		1,
		Served::File(&nowhere.join("model.gguf")),
	)
	.await
	.err()
	.map(|error| error.to_string())
	.unwrap_or_default();
	assert!(error.to_string().starts_with("could not"), "{error}");
}

#[tokio::test]
async fn a_model_that_is_not_here_is_said_before_the_engine_is_looked_for() {
	// Nothing is fetched, not the engine: the model comes first.
	let missing = LocalServer::start_at(
		"http://127.0.0.1:0/v1",
		1,
		Served::File(Path::new("/nonexistent-refinery/model.gguf")),
		"mistralrs.log",
	)
	.await
	.err()
	.map(|error| error.to_string())
	.unwrap_or_default();
	assert!(
		missing
			.to_string()
			.starts_with("there is no model at /nonexistent-refinery/model.gguf"),
		"{missing}"
	);
	assert!(missing.to_string().contains("/models install"), "{missing}");
}

#[test]
fn a_file_goes_to_the_engine_under_f_and_a_directory_under_m() {
	let words = |args: &[OsString]| {
		args.iter()
			.map(|arg| arg.to_string_lossy().into_owned())
			.collect::<Vec<_>>()
	};
	let file = arguments(
		18421,
		Served::File(Path::new("/cache/models/chat/model.gguf")),
	);
	assert_eq!(
		words(&file),
		[
			"serve",
			"--host",
			"127.0.0.1",
			"--port",
			"18421",
			"--no-ui",
			"--token-source",
			"none",
			"-f",
			"/cache/models/chat/model.gguf",
		]
	);
	let dir = arguments(18422, Served::Dir(Path::new("/cache/models/vision")));
	assert_eq!(
		words(&dir)[8..],
		["-m", "/cache/models/vision"],
		"{:?}",
		words(&dir)
	);
	// Nothing is asked of Hugging Face, and no quantisation is chosen here: the file is the
	// model.
	for args in [file, dir] {
		assert!(!words(&args).iter().any(|arg| arg.contains("huggingface")));
		assert!(!words(&args).contains(&"--hf-cache".to_string()));
		assert!(!words(&args).contains(&"--quant".to_string()));
	}
}

#[test]
fn the_engine_sits_under_the_cache_in_its_platform_directory() {
	let dir = engine_dir().unwrap();
	assert_eq!(cache_dir().unwrap().join("engine").join(PLATFORM), dir);
	assert_eq!(
		dir.join(BINARY).file_name().unwrap().to_str().unwrap(),
		BINARY
	);
	assert!((2048..65535).contains(&DEFAULT_PORT));
	assert!(base_url().ends_with("/v1"));
	// The vision model sits one port above the chat model, on the port it has when the chat
	// model is on its own.
	assert_eq!(vision_port(), port() + 1);
	assert_eq!(DEFAULT_VISION_PORT, DEFAULT_PORT + 1);
	assert!(vision_base_url().ends_with("/v1"));
}

#[test]
fn a_system_prompt_goes_out_as_the_text_it_holds() {
	let mut json = serde_json::json!({"model": "default", "messages": [
		{"role": "system", "content": [{"type": "text", "text": "Be terse."}, {"type": "text", "text": "Use tools."}]},
		{"role": "user", "content": [{"type": "text", "text": "hi"}, {"type": "image_url", "image_url": {"url": "x"}}]},
		{"role": "system", "content": [{"type": "image_url", "image_url": {"url": "y"}}]},
		{"role": "system", "content": "already plain"},
		{"role": "assistant", "content": [{"type": "text", "text": "no"}]}
	]});
	plain_system_prompts(&mut json);
	let messages = json["messages"].as_array().unwrap();
	assert_eq!(messages[0]["content"], "Be terse.\n\nUse tools.");
	// A user message, a system message holding more than text, a plain one and an assistant
	// one are each left as they were.
	assert!(messages[1]["content"].is_array());
	assert!(messages[2]["content"].is_array());
	assert_eq!(messages[3]["content"], "already plain");
	assert!(messages[4]["content"].is_array());

	let mut elsewhere = serde_json::json!({"input": [{"role": "system", "content": [{"type": "text", "text": "x"}]}]});
	plain_system_prompts(&mut elsewhere);
	assert!(elsewhere["input"][0]["content"].is_array());
}

#[test]
fn a_chat_request_goes_out_with_thinking_turned_off() {
	let mut json = serde_json::json!({"model": "default", "messages": [{"role": "user", "content": "hi"}]});
	no_thinking(&mut json);
	assert_eq!(
		json["chat_template_kwargs"],
		serde_json::json!({"enable_thinking": false})
	);
	// What a caller set beside it is kept, and the flag is still turned off.
	let mut with_kwargs = serde_json::json!({
		"messages": [{"role": "user", "content": "hi"}],
		"chat_template_kwargs": {"enable_thinking": true, "tools_in_user_message": false}
	});
	no_thinking(&mut with_kwargs);
	assert_eq!(
		with_kwargs["chat_template_kwargs"],
		serde_json::json!({"enable_thinking": false, "tools_in_user_message": false})
	);
	// Anything that carries no messages is left alone.
	let mut other = serde_json::json!({"input": "x"});
	no_thinking(&mut other);
	assert!(other.get("chat_template_kwargs").is_none());
}

#[test]
fn a_log_line_loses_its_colour() {
	assert_eq!(
		plain("\u{1b}[2m2026-12-03\u{1b}[0m INFO started"),
		"2026-12-03 INFO started"
	);
	assert_eq!(
		plain("\u{1b}]8;;https://x\u{7}link\u{1b}]8;;\u{7}!"),
		"link!"
	);
	assert_eq!(plain("plain"), "plain");
	assert_eq!(plain("\u{1b}"), "");
}

#[test]
fn a_port_for_the_engine_is_one_of_this_machine_and_free() {
	let port = free_port().unwrap();
	assert!((1024..=65535).contains(&port), "{port}");
	// Taken and let go: another listener can have it at once.
	let again = std::net::TcpListener::bind(("127.0.0.1", port));
	assert!(again.is_ok(), "the port was not let go: {port}");
}

#[test]
fn the_line_says_what_the_engine_answered_and_how_fast() {
	assert_eq!(
		answered_line(24, Duration::from_millis(1800)),
		"answers: 24 tokens in 1.8 s (13 tok/s)"
	);
	assert_eq!(
		answered_line(40, Duration::from_secs_f64(10.04)),
		"answers: 40 tokens in 10.0 s (4 tok/s)"
	);
	assert_eq!(
		answered_line(0, Duration::from_secs(2)),
		"answers: 0 tokens in 2.0 s (0 tok/s)"
	);
}

#[test]
fn the_check_asks_for_a_few_tokens_of_ok_in_one_completion() {
	let body = probe_body("default");
	assert_eq!(body["model"], "default");
	assert_eq!(body["messages"][0]["role"], "user");
	assert_eq!(body["messages"][0]["content"], "Say OK.");
	assert_eq!(body["max_tokens"], CHECK_TOKENS);
	assert_eq!(body["stream"], false);
	// As every request through `http_client`, thinking is asked off.
	assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
}

#[tokio::test]
async fn a_file_that_is_not_there_is_refused_before_the_engine_is_looked_for() {
	// Nothing is fetched, not the engine: the model comes first.
	let error = check(Path::new("/nonexistent-refinery/model.gguf"))
		.await
		.err()
		.map(|error| error.to_string())
		.unwrap_or_default();
	assert!(
		error.starts_with("the engine did not answer with this model"),
		"{error}"
	);
	assert!(
		error.contains("/nonexistent-refinery/model.gguf"),
		"{error}"
	);
}
