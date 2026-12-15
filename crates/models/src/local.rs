//! The models on this machine, for a session with no provider key.
//!
//! When no key turns up anywhere ([`refinery_base::dotenv`]), or a config says `provider =
//! "local"`, the agent talks to Liquid's LFM2.5-1.2B-Instruct served by mistral.rs on localhost.
//! refinery finds the engine, fetching it once from its release if it is not there, starts the
//! server, waits for it to answer, and stops it with the session. A server already listening on
//! the port is used as it is and left running. The model is a file of its own, put on this machine
//! by [`crate::models`] before this: one of four chat models, whichever the user said answers.
//! The engine is asked for nothing over the network.
//!
//! The vision model (`vision`) is served the same way, by a second server on
//! the port above, started the first time a picture is read.
//!
//! It is a small model and is treated as one: seven tools (`profiles`),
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
	http_client::{DynHttpClient, Exchange, HttpMiddleware, Result as HttpResult},
	wasm_compat::WasmBoxedFuture,
};
use tokio::process::{Child, Command};

use refinery_base::Error;
pub use refinery_base::cache_dir;
use refinery_base::error::Context as _;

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
pub const BINARY: &str = if cfg!(windows) {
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
pub use refinery_base::local::{base_url, port, vision_base_url, vision_port};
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

/// Where the engine is put on this machine, whether it is there yet or not.
pub fn engine_path() -> Option<PathBuf> {
	engine_dir().map(|dir| dir.join(BINARY))
}

/// Whether mistral.rs publishes a build for this platform. An Intel Mac has none.
pub fn engine_buildable() -> bool {
	ENGINE.is_some()
}

/// The model a server at `base` serves, or `None` when nothing answers there.
pub(crate) fn probe<'a>(base: &'a str) -> refinery_base::BoxedFuture<'a, Option<String>> {
	std::boxed::Box::pin(probe_chain(base))
}

async fn probe_chain(base: &str) -> Option<String> {
	refinery_base::install_tls_provider();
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

/// Whether a server already answers at `base`, whatever it serves.
pub fn answering_at<'a>(base: &'a str) -> refinery_base::BoxedFuture<'a, bool> {
	std::boxed::Box::pin(answering_at_chain(base))
}

async fn answering_at_chain(base: &str) -> bool {
	probe(base).await.is_some()
}

static MODEL_ID: OnceLock<String> = OnceLock::new();

/// What goes in a request's `model` field: whatever the server in use says it serves.
pub(crate) fn wire_model_id() -> &'static str {
	MODEL_ID.get().map(String::as_str).unwrap_or(OWNED_MODEL_ID)
}

/// An HTTP client for the server on this machine: the one every model is talked to through,
/// with `wait` to answer, and with the system prompt put back into the shape the server takes,
/// and thinking turned off.
pub(crate) fn http_client(wait: Option<Duration>) -> DynHttpClient {
	DynHttpClient::new(super::model::transport(wait))
		.with_middleware(PlainSystemPrompt)
		.with_middleware(NoThinking)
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

/// The engine passes `chat_template_kwargs` to the model's chat template. Qwen3 thinks before it
/// answers unless it is told not to: the same tool call took 150 tokens and ten seconds with
/// thinking on, and 22 tokens and under three with it off. A template that says nothing of
/// `enable_thinking` ignores it, so it is sent with every chat request. What a caller set beside
/// it is kept.
#[derive(Clone, Copy, Default)]
struct NoThinking;

impl HttpMiddleware for NoThinking {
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
			no_thinking(&mut json);
			match serde_json::to_vec(&json) {
				Ok(flat) => Ok(Bytes::from(flat)),
				// It parsed, so this does not happen; the request goes out as it was regardless.
				Err(_) => Ok(body),
			}
		})
	}
}

/// A request that carries messages is a chat request, and gets `enable_thinking: false` in its
/// chat template's kwargs. Anything else is left alone.
fn no_thinking(json: &mut serde_json::Value) {
	if json.get("messages").is_none() {
		return;
	}
	match json.get_mut("chat_template_kwargs") {
		Some(serde_json::Value::Object(kwargs)) => {
			kwargs.insert("enable_thinking".to_string(), false.into());
		}
		_ => {
			json["chat_template_kwargs"] = serde_json::json!({"enable_thinking": false});
		}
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
pub struct LocalServer {
	child: Option<Child>,
	/// What the server says it serves, for the `model` field of a request.
	serving: String,
}

impl LocalServer {
	/// Make sure a server answers at [`base_url`] with the chat model in `file`, starting one if
	/// nothing does.
	pub fn start_chat<'a>(
		file: &'a Path,
	) -> refinery_base::BoxedFuture<'a, Result<Self, Error>> {
		std::boxed::Box::pin(Self::start_chat_chain(file))
	}

	async fn start_chat_chain(file: &Path) -> Result<Self, Error> {
		let server =
			Self::start_at(&base_url(), port(), Served::File(file), "mistralrs.log").await?;
		let _ = MODEL_ID.set(server.serving.clone());
		Ok(server)
	}

	/// The same for the vision model in `dir`, at [`vision_base_url`].
	pub fn start_vision<'a>(
		dir: &'a Path,
	) -> refinery_base::BoxedFuture<'a, Result<Self, Error>> {
		std::boxed::Box::pin(Self::start_vision_chain(dir))
	}

	async fn start_vision_chain(dir: &Path) -> Result<Self, Error> {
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
	) -> Result<Self, Error> {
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
				"there is no model at {}: `refinery doctor --fetch` brings the one that answers, and /models install <id> puts any of them there",
				model.display()
			).into());
		}
		let engine = fetch_engine().await?;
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
	) -> Result<Self, Error> {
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
			if let Some(status) = child.try_wait()? {
				return Err(format!(
					"the local engine stopped while starting ({status}). {}",
					last_log_line(&log).await
				)
				.into());
			}
			if started.elapsed() > START_TIMEOUT {
				return Err(format!(
					"the local engine did not answer in {}s. {}",
					START_TIMEOUT.as_secs(),
					last_log_line(&log).await
				)
				.into());
			}
			tokio::time::sleep(Duration::from_millis(250)).await;
		}
	}

	/// Whether this session started the server, as opposed to finding one already running.
	pub fn started_here(&self) -> bool {
		self.child.is_some()
	}

	/// What the server says it serves, for the `model` field of a request to it.
	pub fn serving(&self) -> &str {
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
) -> Result<Child, Error> {
	if let Some(dir) = log.parent() {
		tokio::fs::create_dir_all(dir)
			.await
			.context(format!("could not create {}", dir.display()))?;
	}
	let over = matches!(tokio::fs::metadata(log).await, Ok(meta) if meta.len() > LOG_LIMIT);
	let mut options = tokio::fs::OpenOptions::new();
	options.create(true).append(!over).truncate(over);
	let out = options
		.open(log)
		.await
		.context(format!("could not write {}", log.display()))?;
	let out = out.into_std().await;
	let err = out
		.try_clone()
		.context(format!("could not write {}", log.display()))?;
	let threads = std::thread::available_parallelism()
		.map(|n| n.get())
		.unwrap_or(1)
		.min(MAX_THREADS)
		.to_string();
	let mut command = Command::new(engine);
	// The engine serves this session, and is a child all the same: it is not told this run's
	// keys, only what [`refinery_base::keys::child_environment`] keeps, and the thread and
	// cache variables it is set on purpose below.
	command.env_clear();
	command.envs(refinery_base::keys::child_environment());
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
	command
		.spawn()
		.map_err(|e| {
			format!(
				"could not start the local engine at {}: {e}",
				engine.display()
			)
		})
		.map_err(Error::from)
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
pub fn fetch_engine() -> refinery_base::BoxedFuture<'static, Result<PathBuf, Error>> {
	std::boxed::Box::pin(fetch_engine_chain())
}

async fn fetch_engine_chain() -> Result<PathBuf, Error> {
	let dir = engine_dir().ok_or_else(no_home)?;
	let path = dir.join(BINARY);
	if path.is_file() {
		return Ok(path);
	}
	let Some((file, checksum)) = ENGINE else {
		return Err(format!(
			"no API key was found, and mistral.rs has no build for this platform. Put a `{BINARY}` binary at {} yourself, or add a key. {}",
			path.display(),
			refinery_base::dotenv::key_lookup_message()
		).into());
	};
	tokio::fs::create_dir_all(&dir)
		.await
		.context(format!("could not create {}", dir.display()))?;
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
		).into());
	}
	Ok(path)
}

async fn fetch_and_unpack(
	file: &str,
	checksum: &str,
	dir: &Path,
	download: &Path,
) -> Result<(), Error> {
	refinery_base::install_tls_provider();
	let client = reqwest::Client::builder()
		.timeout(Duration::from_secs(10 * 60))
		.build()
		.context("HTTP client setup failed")?;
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
	if refinery_base::sha256_hex(&bytes) != checksum {
		return Err(
			"the mistral.rs engine did not match the checksum its release reports, so it was not installed".into(),
		);
	}
	tokio::fs::write(download, &bytes)
		.await
		.context(format!("could not write {}", download.display()))?;
	// `tar` unpacks both shapes the release comes in, on every system it is built for.
	let unzip = if cfg!(windows) { "-xf" } else { "-xzf" };
	let mut tar = Command::new("tar");
	// Even the unpacker is a child, and gets the filtered environment like the rest.
	tar.env_clear();
	tar.envs(refinery_base::keys::child_environment());
	let status = tar
		.arg(unzip)
		.arg(download)
		.arg("-C")
		.arg(dir)
		.status()
		.await
		.context("could not unpack the engine, `tar` would not run")?;
	if !status.success() {
		return Err(format!("could not unpack the engine: `tar` exited with {status}").into());
	}
	Ok(())
}

/// How long the engine has to answer the one completion the check asks for: a model has already
/// been read into memory by then, and this is only its first words.
const CHECK_TIMEOUT: Duration = Duration::from_secs(120);
/// The most tokens the check asks for: "Say OK." needs few.
const CHECK_TOKENS: u64 = 8;
/// The log a checked engine writes to, under the cache's logs.
const CHECK_LOG: &str = "mistralrs-check.log";

/// Whether the engine can serve `file`, asked once: the engine is started on a port nothing
/// else has, asked for a few tokens, and stopped. The line says how it answered, and the error
/// says why it did not. What [`crate::machine`] guesses from sizes is an estimate; this is the
/// check that settles whether a model really runs here.
pub fn check(file: &Path) -> refinery_base::BoxedFuture<'static, Result<String, Error>> {
	// The path is owned, for the future is held beyond the call.
	std::boxed::Box::pin(check_chain(file.to_path_buf()))
}

async fn check_chain(file: PathBuf) -> Result<String, Error> {
	// Said before the engine is looked for, as [`LocalServer::start_at`] says it of a server:
	// nothing is fetched for a model that is not there.
	if !file.exists() {
		return Err(format!(
			"the engine did not answer with this model: there is no model at {}",
			file.display()
		)
		.into());
	}
	let cache = cache_dir().ok_or_else(no_home)?;
	let log = cache.join("logs").join(CHECK_LOG);
	let port = free_port()?;
	let engine = fetch_engine().await?;
	let base = format!("http://127.0.0.1:{port}/v1");
	// `start_engine`, not `start_chat`: the session's `serving` id is not this check's to set.
	let mut server =
		LocalServer::start_engine(&base, &engine, log.clone(), port, Served::File(&file))
			.await
			.map_err(|error| format!("the engine did not answer with this model. {error}"))?;
	let answered = answer_of(&base, server.serving()).await;
	// The child is gone before the caller goes on, whatever the answer was: the check holds
	// nothing of the machine but the line.
	if let Some(mut child) = server.child.take() {
		let _ = child.kill().await;
		let _ = child.wait().await;
	}
	match answered {
		Ok((tokens, took)) => Ok(answered_line(tokens, took)),
		Err(error) => Err(Error::from(format!(
			"the engine did not answer with this model. {}",
			last_log_line(&log).await
		))
		.under(error)),
	}
}

/// A port nothing else has: taken from the stack and let go at once, for the engine to be
/// started on before anything else asks for one.
fn free_port() -> Result<u16, Error> {
	let listener = std::net::TcpListener::bind("127.0.0.1:0")
		.context("no port for the engine to answer on")?;
	listener
		.local_addr()
		.context("no port for the engine to answer on")
		.map(|addr| addr.port())
}

/// The one non-streaming chat completion the check asks for, and the time from the send to the
/// whole answer, with the tokens the engine says it wrote.
async fn answer_of(base: &str, model: &str) -> Result<(u64, Duration), Error> {
	refinery_base::install_tls_provider();
	// A proxy in the environment is for the internet, not for this machine: the probe's client
	// has none either.
	let client = reqwest::Client::builder()
		.no_proxy()
		.timeout(CHECK_TIMEOUT)
		.build()
		.context("HTTP client setup failed")?;
	let started = Instant::now();
	let said: serde_json::Value = client
		.post(format!("{base}/chat/completions"))
		.json(&probe_body(model))
		.send()
		.await
		.and_then(|response| response.error_for_status())
		.context("the completion came to nothing")?
		.json()
		.await
		.context("the completion did not come back in the shape a chat completion is")?;
	let tokens = said
		.get("usage")
		.and_then(|usage| usage.get("completion_tokens"))
		.and_then(serde_json::Value::as_u64)
		.ok_or_else(|| "the completion said no token count".to_string())?;
	Ok((tokens, started.elapsed()))
}

/// What the check asks: one non-streaming completion of a few tokens, thinking turned off as
/// every request through [`http_client`] is.
fn probe_body(model: &str) -> serde_json::Value {
	serde_json::json!({
		"model": model,
		"messages": [{"role": "user", "content": "Say OK."}],
		"max_tokens": CHECK_TOKENS,
		"stream": false,
		"chat_template_kwargs": {"enable_thinking": false},
	})
}

/// The line for the screen from what the engine answered: `answers: 24 tokens in 1.8 s (13
/// tok/s)`.
fn answered_line(tokens: u64, took: Duration) -> String {
	let seconds = took.as_secs_f64();
	let pace = (tokens as f64 / seconds).round() as u64;
	format!("answers: {tokens} tokens in {seconds:.1} s ({pace} tok/s)")
}

#[cfg(test)]
mod tests;
