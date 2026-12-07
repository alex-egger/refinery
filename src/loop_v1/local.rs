//! The models on this machine, for a session with no provider key.
//!
//! When no key turns up anywhere ([`crate::loop_v1::dotenv`]), or a config says `provider =
//! "local"`, the agent talks to Liquid's LFM2.5-1.2B-Instruct served by mistral.rs on localhost.
//! refinery finds the engine, fetching it once from its release if it is not there, starts the
//! server, waits for it to answer, and stops it with the session. A server already listening on
//! the port is used as it is and left running. The model is a file of its own, put on this machine
//! by [`crate::loop_v1::models`] before this; the engine is asked for nothing over the network.
//!
//! The vision model ([`crate::loop_v1::vision`]) is served the same way, by a second server on
//! the port above, started the first time a picture is read.
//!
//! It is a small model and is treated as one: seven tools ([`crate::loop_v1::catalog::profiles`]),
//! an eighth where a vision model is beside it, a short prompt, a short history, and chat
//! completions, the one route on which it finishes a tool call.

use std::{
	ffi::OsString,
	path::{Path, PathBuf},
	sync::OnceLock,
	time::{Duration, Instant},
};

use bytes::Bytes;
use http::HeaderMap;
use rig::{
	http_client::{
		DynHttpClient, Exchange, HttpMiddleware, ReqwestClient, Result as HttpResult,
	},
	wasm_compat::WasmBoxedFuture,
};
use tokio::process::{Child, Command};

pub(crate) use refinery_base::cache_dir;

/// The mistral.rs release the engine comes from, with the checksum GitHub reports for each file.
/// An Intel Mac has no build.
const ENGINE: Option<(&str, &str)> = if cfg!(all(target_arch = "x86_64", target_os = "linux"))
{
	Some((
		"mistralrs-cpu-x86_64-unknown-linux-gnu.tar.gz",
		"9b542da90b6541abd599ff275e3246fa6e144885bdcd67d1f0aefdba1729f7b5",
	))
} else if cfg!(all(target_arch = "aarch64", target_os = "linux")) {
	Some((
		"mistralrs-cpu-aarch64-unknown-linux-gnu.tar.gz",
		"760f10bf201a1b26ce6b1caa6cd9f09b091f7ba3252af40493975ab50312ec1a",
	))
} else if cfg!(all(target_arch = "x86_64", target_os = "windows")) {
	Some((
		"mistralrs-cpu-x86_64-pc-windows-msvc.zip",
		"64d567c299a5c97ef265aa0362649aafb968af47706810df640f74fe8ea4702a",
	))
} else if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
	Some((
		"mistralrs-metal-aarch64-apple-darwin.tar.gz",
		"dcfb2e6c43692e391e3bfa8a0f1e3140447a492d5af0ae00731476eb67641815",
	))
} else {
	None
};
const RELEASE: &str = "https://github.com/EricLBuehler/mistral.rs/releases/download/v0.9.5";
const BINARY: &str = if cfg!(windows) {
	"mistralrs.exe"
} else {
	"mistralrs"
};

/// The directory under the cache that holds this platform's engine.
const PLATFORM: &str = if cfg!(all(target_arch = "x86_64", target_os = "linux")) {
	"x86_64-linux"
} else if cfg!(all(target_arch = "aarch64", target_os = "linux")) {
	"aarch64-linux"
} else if cfg!(all(target_arch = "x86_64", target_os = "windows")) {
	"x86_64-windows"
} else if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
	"aarch64-macos"
} else {
	"unknown"
};

/// What a server refinery started names the model it serves.
const OWNED_MODEL_ID: &str = "default";
pub(crate) use refinery_base::local::{base_url, port, vision_base_url, vision_port};
/// Past this, more threads made the model slower rather than faster.
const MAX_THREADS: usize = 12;
/// How long a starting server gets: the model is here already, and this is the time it takes to
/// read it into memory on a slow machine.
const START_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// The engine's log is started over once it passes this.
const LOG_LIMIT: u64 = 1024 * 1024;

fn engine_dir() -> Option<PathBuf> {
	cache_dir().map(|cache| cache.join("engine").join(PLATFORM))
}

/// The model a server at `base` serves, or `None` when nothing answers there.
async fn probe(base: &str) -> Option<String> {
	crate::install_tls_provider();
	// A proxy in the environment is for the internet, not for this machine.
	let client = reqwest::Client::builder()
		.no_proxy()
		.connect_timeout(Duration::from_millis(500))
		.timeout(Duration::from_secs(2))
		.build()
		.ok()?;
	let list: serde_json::Value = client
		.get(format!("{base}/models"))
		.send()
		.await
		.ok()?
		.json()
		.await
		.ok()?;
	let id = list.get("data")?.as_array()?.first()?.get("id")?.as_str()?;
	(!id.is_empty()).then(|| id.to_string())
}

static MODEL_ID: OnceLock<String> = OnceLock::new();

/// What goes in a request's `model` field: whatever the server in use says it serves.
pub(crate) fn wire_model_id() -> &'static str {
	MODEL_ID.get().map(String::as_str).unwrap_or(OWNED_MODEL_ID)
}

/// An HTTP client for the server on this machine: the usual one, with the system prompt put back
/// into the shape the server takes.
pub(crate) fn http_client() -> DynHttpClient {
	DynHttpClient::new(ReqwestClient::default()).with_middleware(PlainSystemPrompt)
}

/// The server takes a `system` message whose content is a list for an image message and refuses
/// it, and the client library always writes a system prompt as a one-part list. On the way out,
/// a list of nothing but text is put back into the string it was.
#[derive(Clone, Copy, Default)]
struct PlainSystemPrompt;

impl HttpMiddleware for PlainSystemPrompt {
	fn before_request_body<'a>(
		&'a self,
		_exchange: Exchange<'a>,
		_headers: &'a HeaderMap,
		body: Bytes,
	) -> WasmBoxedFuture<'a, HttpResult<Bytes>> {
		Box::pin(async move {
			let Ok(mut json) = serde_json::from_slice::<serde_json::Value>(&body) else {
				return Ok(body);
			};
			plain_system_prompts(&mut json);
			match serde_json::to_vec(&json) {
				Ok(flat) => Ok(Bytes::from(flat)),
				// It parsed, so this does not happen; the request goes out as it was regardless.
				Err(_) => Ok(body),
			}
		})
	}
}

/// Every `system` message in `json` whose content is a list of text parts gets that text as a
/// string instead. Anything else is left alone.
fn plain_system_prompts(json: &mut serde_json::Value) {
	let Some(messages) = json
		.get_mut("messages")
		.and_then(serde_json::Value::as_array_mut)
	else {
		return;
	};
	for message in messages {
		let is_system =
			message.get("role").and_then(serde_json::Value::as_str) == Some("system");
		let Some(parts) = message.get("content").and_then(serde_json::Value::as_array) else {
			continue;
		};
		if !is_system {
			continue;
		}
		// The text of every part, as long as each one of them is text.
		let text: Option<Vec<&str>> = parts
			.iter()
			.map(|part| {
				let is_text = part.get("type").and_then(|kind| kind.as_str()) == Some("text");
				is_text
					.then(|| part.get("text").and_then(|text| text.as_str()))
					.flatten()
			})
			.collect();
		if let Some(text) = text {
			message["content"] = serde_json::Value::String(text.join("\n\n"));
		}
	}
}

/// What a server is asked to serve: the chat model, as one GGUF file, or the vision model, as a
/// directory in the layout of its repository.
#[derive(Debug, Clone, Copy)]
enum Served<'a> {
	File(&'a Path),
	Dir(&'a Path),
}

impl<'a> Served<'a> {
	fn path(self) -> &'a Path {
		match self {
			Served::File(path) | Served::Dir(path) => path,
		}
	}
}

/// A mistral.rs server on this machine. A session's server is stopped when the session ends; one
/// that was already running is left as it was.
pub(crate) struct LocalServer {
	child: Option<Child>,
	/// What the server says it serves, for the `model` field of a request.
	serving: String,
}

impl LocalServer {
	/// Make sure a server answers at [`base_url`] with the chat model in `file`, starting one if
	/// nothing does.
	pub(crate) async fn start_chat(file: &Path) -> Result<Self, String> {
		let server =
			Self::start_at(&base_url(), port(), Served::File(file), "mistralrs.log").await?;
		let _ = MODEL_ID.set(server.serving.clone());
		Ok(server)
	}

	/// The same for the vision model in `dir`, at [`vision_base_url`].
	pub(crate) async fn start_vision(dir: &Path) -> Result<Self, String> {
		Self::start_at(
			&vision_base_url(),
			vision_port(),
			Served::Dir(dir),
			"mistralrs-vision.log",
		)
		.await
	}

	/// The same, for a server at `base` on `port` writing its log to `log` under the cache's logs.
	async fn start_at(
		base: &str,
		port: u16,
		served: Served<'_>,
		log: &str,
	) -> Result<Self, String> {
		if let Some(id) = probe(base).await {
			return Ok(Self {
				child: None,
				serving: id,
			});
		}
		// Said before the engine is looked for: nothing is fetched for a model that is not here.
		let model = served.path();
		if !model.exists() {
			return Err(format!(
				"there is no model at {}: /models install <id> puts one there",
				model.display()
			));
		}
		let engine = ensure_engine().await?;
		let cache = cache_dir().ok_or_else(no_home)?;
		Self::start_engine(base, &engine, cache.join("logs").join(log), port, served).await
	}

	/// Start the engine at `engine` and wait until it answers at `base`.
	async fn start_engine(
		base: &str,
		engine: &Path,
		log: PathBuf,
		port: u16,
		served: Served<'_>,
	) -> Result<Self, String> {
		let started = Instant::now();
		let mut child = spawn(engine, &log, port, served).await?;
		// The engine answers once the model is in memory.
		loop {
			if let Some(id) = probe(base).await {
				return Ok(Self {
					child: Some(child),
					serving: id,
				});
			}
			if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
				return Err(format!(
					"the local engine stopped while starting ({status}). {}",
					last_log_line(&log).await
				));
			}
			if started.elapsed() > START_TIMEOUT {
				return Err(format!(
					"the local engine did not answer in {}s. {}",
					START_TIMEOUT.as_secs(),
					last_log_line(&log).await
				));
			}
			tokio::time::sleep(Duration::from_millis(250)).await;
		}
	}

	/// Whether this session started the server, as opposed to finding one already running.
	pub(crate) fn started_here(&self) -> bool {
		self.child.is_some()
	}

	/// What the server says it serves, for the `model` field of a request to it.
	pub(crate) fn serving(&self) -> &str {
		&self.serving
	}
}

fn no_home() -> String {
	"no home directory: the engine and the model live in ~/.cache/refinery".to_string()
}

async fn spawn(
	engine: &Path,
	log: &Path,
	port: u16,
	served: Served<'_>,
) -> Result<Child, String> {
	if let Some(dir) = log.parent() {
		tokio::fs::create_dir_all(dir)
			.await
			.map_err(|e| format!("could not create {}: {e}", dir.display()))?;
	}
	let over = matches!(tokio::fs::metadata(log).await, Ok(meta) if meta.len() > LOG_LIMIT);
	let mut options = tokio::fs::OpenOptions::new();
	options.create(true).append(!over).truncate(over);
	let out = options
		.open(log)
		.await
		.map_err(|e| format!("could not write {}: {e}", log.display()))?;
	let out = out.into_std().await;
	let err = out
		.try_clone()
		.map_err(|e| format!("could not write {}: {e}", log.display()))?;
	let threads = std::thread::available_parallelism()
		.map(|n| n.get())
		.unwrap_or(1)
		.min(MAX_THREADS)
		.to_string();
	let mut command = Command::new(engine);
	command
		.args(arguments(port, served))
		.env("RAYON_NUM_THREADS", &threads)
		.env("CANDLE_NUM_THREADS", &threads)
		.env("NO_COLOR", "1")
		// The model is a file of ours. The engine is told to look nowhere else, so nothing is
		// fetched at a start and nothing is written to a cache of its own.
		.env("HF_HUB_OFFLINE", "1")
		.stdin(std::process::Stdio::null())
		.stdout(out)
		.stderr(err)
		.kill_on_drop(true);
	// It stays in the TUI's process group on purpose. The TUI reads Ctrl-C as a key in raw mode,
	// and a terminal that goes away takes the engine with it instead of leaving it running.
	command.spawn().map_err(|e| {
		format!(
			"could not start the local engine at {}: {e}",
			engine.display()
		)
	})
}

/// What the engine is started with. A GGUF file goes under `-f`: given as `-m`, the engine's
/// loader says it cannot tell what the model is. A directory goes under `-m`. The model is public,
/// so no token is read to get at it.
fn arguments(port: u16, served: Served<'_>) -> Vec<OsString> {
	let mut args: Vec<OsString> = [
		"serve",
		"--host",
		"127.0.0.1",
		"--port",
		&port.to_string(),
		"--no-ui",
		"--token-source",
		"none",
	]
	.into_iter()
	.map(OsString::from)
	.collect();
	match served {
		Served::File(file) => {
			args.push("-f".into());
			args.push(file.as_os_str().to_os_string());
		}
		Served::Dir(dir) => {
			args.push("-m".into());
			args.push(dir.as_os_str().to_os_string());
		}
	}
	args
}

/// The last line the engine wrote, for an error: plain text, and no longer than a screen row.
async fn last_log_line(log: &Path) -> String {
	let text = tokio::fs::read_to_string(log).await.unwrap_or_default();
	let Some(line) = text.lines().rev().find(|line| !line.trim().is_empty()) else {
		return format!("Its log is at {}.", log.display());
	};
	let tail: String = plain(line)
		.chars()
		.rev()
		.take(240)
		.collect::<Vec<_>>()
		.into_iter()
		.rev()
		.collect();
	format!("Last line of its log: {tail}")
}

/// The line without its terminal colour escapes.
fn plain(line: &str) -> String {
	let mut out = String::with_capacity(line.len());
	let mut chars = line.chars();
	while let Some(c) = chars.next() {
		if c != '\u{1b}' {
			out.push(c);
			continue;
		}
		match chars.next() {
			Some('[') => chars
				.by_ref()
				.take_while(|c| !('@'..='~').contains(c))
				.count(),
			Some(']') => chars.by_ref().take_while(|c| *c != '\u{7}').count(),
			_ => 0,
		};
	}
	out
}

/// Put the engine at its place, downloading it from the release if it is not there yet.
async fn ensure_engine() -> Result<PathBuf, String> {
	let dir = engine_dir().ok_or_else(no_home)?;
	let path = dir.join(BINARY);
	if path.is_file() {
		return Ok(path);
	}
	let Some((file, checksum)) = ENGINE else {
		return Err(format!(
			"no API key was found, and mistral.rs has no build for this platform. Put a `{BINARY}` binary at {} yourself, or add a key. {}",
			path.display(),
			crate::loop_v1::dotenv::key_lookup_message()
		));
	};
	tokio::fs::create_dir_all(&dir)
		.await
		.map_err(|e| format!("could not create {}: {e}", dir.display()))?;
	// Each session downloads under a name of its own, so two starting at once never write to one
	// file, and a half-written download is never mistaken for the engine.
	let download = dir.join(format!("download-{}", std::process::id()));
	let result = fetch_and_unpack(file, checksum, &dir, &download).await;
	let _ = tokio::fs::remove_file(&download).await;
	result?;
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt;
		let _ =
			tokio::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).await;
	}
	if !path.is_file() {
		return Err(format!(
			"the download from mistral.rs held no engine for this platform; nothing was installed at {}",
			path.display()
		));
	}
	Ok(path)
}

async fn fetch_and_unpack(
	file: &str,
	checksum: &str,
	dir: &Path,
	download: &Path,
) -> Result<(), String> {
	crate::install_tls_provider();
	let client = reqwest::Client::builder()
		.timeout(Duration::from_secs(10 * 60))
		.build()
		.map_err(|e| format!("HTTP client setup failed: {e}"))?;
	let unreachable =
		|e: reqwest::Error| format!("could not download the mistral.rs engine: {e}");
	let response = client
		.get(format!("{RELEASE}/{file}"))
		.send()
		.await
		.and_then(|response| response.error_for_status())
		.map_err(unreachable)?;
	let bytes = response.bytes().await.map_err(unreachable)?;
	// The engine is some tens of megabytes, small enough to hold in memory while it is checked.
	let digest = ring::digest::digest(&ring::digest::SHA256, &bytes);
	if hex(digest.as_ref()) != checksum {
		return Err(
			"the mistral.rs engine did not match the checksum its release reports, so it was not installed".to_string(),
		);
	}
	tokio::fs::write(download, &bytes)
		.await
		.map_err(|e| format!("could not write {}: {e}", download.display()))?;
	// `tar` unpacks both shapes the release comes in, on every system it is built for.
	let unzip = if cfg!(windows) { "-xf" } else { "-xzf" };
	let status = Command::new("tar")
		.arg(unzip)
		.arg(download)
		.arg("-C")
		.arg(dir)
		.status()
		.await
		.map_err(|e| format!("could not unpack the engine, `tar` would not run: {e}"))?;
	if !status.success() {
		return Err(format!(
			"could not unpack the engine: `tar` exited with {status}"
		));
	}
	Ok(())
}

fn hex(bytes: &[u8]) -> String {
	bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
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
		.unwrap_or_default();
		assert!(error.starts_with("could not"), "{error}");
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
		.unwrap_or_default();
		assert!(
			missing.starts_with("there is no model at /nonexistent-refinery/model.gguf"),
			"{missing}"
		);
		assert!(missing.contains("/models install"), "{missing}");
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
	fn a_checksum_prints_the_way_the_release_does() {
		assert_eq!(hex(&[0xde, 0xad, 0xbe, 0xef]), "deadbeef");
		assert_eq!(hex(&[]), "");
	}
}
