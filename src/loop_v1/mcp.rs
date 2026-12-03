//! Model Context Protocol (MCP) child-process client hub.
//!
//! Spawns configured external MCP tool servers concurrently with bounded timeouts,
//! emits live [`McpBootEvent`] telemetry for the animated startup UI, converts
//! advertised schemas into [`rig::tool::DynamicTool`]s, and retains live
//! [`McpConnection`] handles for the lifetime of [`ToolRegistry`](super::tools::ToolRegistry).

use std::{
	borrow::Cow,
	collections::BTreeMap,
	process::Stdio,
	sync::{LazyLock, RwLock},
	time::{Duration, Instant},
};

use rig::tool::{DynamicTool, rmcp::McpConnection};
use rmcp::{ServiceExt, transport::TokioChildProcess};
use serde::{Deserialize, Serialize};
use tokio::{process::Command, sync::mpsc, task::JoinSet, time};

use crate::Result;

/// Maximum wall-clock time allowed for a single MCP server to boot and list its tools.
const MCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Per-client deadline when cancelling MCP connections during shutdown.
const MCP_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

/// Declarative specification for an external stdio MCP server process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerSpec {
	/// Short identifier displayed in status banners and `/tools`.
	pub name: Cow<'static, str>,
	/// Whitespace-delimited command line used to spawn the stdio MCP server.
	pub command: Cow<'static, str>,
	/// When true, the server is parsed but never spawned at startup.
	#[serde(default)]
	pub disabled: bool,
	/// Extra environment variables injected into the MCP child process.
	#[serde(default)]
	pub env: BTreeMap<String, String>,
}

impl McpServerSpec {
	pub const fn new_static(name: &'static str, command: &'static str) -> Self {
		Self {
			name: Cow::Borrowed(name),
			command: Cow::Borrowed(command),
			disabled: false,
			env: BTreeMap::new(),
		}
	}
}

/// Default MCP servers connected at startup when `mcp_servers` is omitted in `.env.toml`.
pub const DEFAULT_MCP_SERVERS: &[McpServerSpec] = &[
	McpServerSpec::new_static("ddgs", "ddgs mcp"),
	McpServerSpec::new_static("time", "uvx mcp-server-time"),
	McpServerSpec::new_static(
		"cdp",
		"npx -y chrome-devtools-mcp@latest --no-usage-statistics --executable-path /usr/bin/chromium-browser",
	),
	McpServerSpec::new_static(
		"sequential_thinking",
		"npx -y @modelcontextprotocol/server-sequential-thinking",
	),
	McpServerSpec::new_static("open_osint", "uvx --from openosint openosint-mcp"),
];
/// Live per-server progress event emitted while [`McpHub::connect`] is running.
#[derive(Debug, Clone)]
pub enum McpBootEvent {
	Ready {
		name: String,
		tool_count: usize,
		elapsed: Duration,
	},
	Failed {
		name: String,
		elapsed: Duration,
	},
}

/// Aggregated tools, status metadata, and live client handles from connected MCP servers.
pub struct McpHub {
	/// Dynamically registered MCP tools ready to mount on a [`rig::tool::server::ToolServer`].
	pub tools: Vec<DynamicTool>,
	/// Discovered tools grouped by sanitized server id for deterministic incremental merges.
	pub tools_by_server: BTreeMap<String, Vec<DynamicTool>>,
	/// Sorted `(server_name, tool_count)` pairs for MCP servers that connected successfully.
	pub connected: Vec<(String, usize)>,
	/// Non-fatal startup or tool-registration warnings surfaced in the boot banner.
	pub warnings: Vec<String>,
	/// Retains active MCP child-process connections for the lifetime of the registry.
	pub clients: BTreeMap<String, McpConnection>,
}

struct ServerConnectOutcome {
	name: String,
	client: Option<McpConnection>,
	tools: Vec<DynamicTool>,
	warnings: Vec<String>,
}

impl McpHub {
	/// Spawn and query all enabled `specs` concurrently, streaming optional
	/// [`McpBootEvent`] updates as each server resolves. Failures are isolated
	/// into [`Self::warnings`], and results are reassembled in configured order
	/// so tool and status output stays deterministic regardless of which child
	/// process answers first.
	pub async fn connect(
		specs: &[McpServerSpec],
		progress_tx: Option<mpsc::UnboundedSender<McpBootEvent>>,
	) -> Self {
		Self::connect_impl(specs, progress_tx, true).await
	}

	/// Connect selected servers without replacing the global catalog. Used for incremental
	/// discovery at a turn boundary; the caller republishes the merged catalog atomically.
	pub(crate) async fn connect_unpublished(specs: &[McpServerSpec]) -> Self {
		Self::connect_impl(specs, None, false).await
	}

	async fn connect_impl(
		specs: &[McpServerSpec],
		progress_tx: Option<mpsc::UnboundedSender<McpBootEvent>>,
		publish_catalog: bool,
	) -> Self {
		let mut pending = JoinSet::new();
		for (index, spec) in specs.iter().cloned().enumerate() {
			if spec.disabled {
				continue;
			}
			let tx = progress_tx.clone();
			pending.spawn(async move { (index, connect_single_server(spec, tx).await) });
		}

		// Collect whichever server finishes first, then restore config order.
		let mut completed = Vec::with_capacity(pending.len());
		while let Some(joined) = pending.join_next().await {
			match joined {
				Ok(result) => completed.push(result),
				Err(err) => {
					// A panicking startup task must not abort the whole boot.
					completed.push((
						usize::MAX,
						ServerConnectOutcome {
							name: "unknown".to_string(),
							client: None,
							tools: Vec::new(),
							warnings: vec![format!("MCP startup task failed: {err}")],
						},
					));
				}
			}
		}
		completed.sort_by_key(|(index, _)| *index);

		let mut clients = BTreeMap::new();
		let mut tools_by_server = BTreeMap::new();
		let mut connected = Vec::new();
		let mut warnings = Vec::new();

		for (_, outcome) in completed {
			warnings.extend(outcome.warnings);
			let Some(conn) = outcome.client else {
				continue;
			};
			let id = sanitize_id(&outcome.name);
			if id.is_empty() || clients.contains_key(&id) {
				warnings.push(format!(
					"MCP server '{}' has an invalid or duplicate id; skipped",
					outcome.name
				));
				continue;
			}
			connected.push((outcome.name, outcome.tools.len()));
			clients.insert(id.clone(), conn);
			tools_by_server.insert(id, outcome.tools);
		}
		connected.sort_by(|(a, _), (b, _)| a.cmp(b));

		let tools: Vec<DynamicTool> = tools_by_server.values().flatten().cloned().collect();
		if publish_catalog {
			publish_shared_mcp_catalog(&tools_by_server);
		}

		Self {
			tools,
			tools_by_server,
			connected,
			warnings,
			clients,
		}
	}

	/// Cancel all live MCP connections concurrently with a bounded deadline per
	/// service. Returns names that did not close in time so callers can log them
	/// without blocking TUI exit or `/mcp reload` on an unresponsive subprocess.
	#[allow(dead_code)]
	pub async fn shutdown(self) -> Vec<String> {
		Self::shutdown_clients(self.clients).await
	}

	/// Concurrently close a map of active MCP connections within [`MCP_SHUTDOWN_TIMEOUT`].
	pub async fn shutdown_clients(clients: BTreeMap<String, McpConnection>) -> Vec<String> {
		let mut pending = JoinSet::new();
		for (name, client) in clients {
			pending.spawn(async move {
				let closed = time::timeout(MCP_SHUTDOWN_TIMEOUT, client.close())
					.await
					.is_ok();
				(name, closed)
			});
		}

		let mut stalled = Vec::new();
		while let Some(joined) = pending.join_next().await {
			match joined {
				Ok((_, true)) => {}
				Ok((name, false)) => stalled.push(name),
				Err(err) => stalled.push(format!("MCP shutdown task failed: {err}")),
			}
		}
		stalled.sort();
		stalled
	}
}

/// Connect one configured server with its own bounded startup deadline.
async fn connect_single_server(
	spec: McpServerSpec,
	progress_tx: Option<mpsc::UnboundedSender<McpBootEvent>>,
) -> ServerConnectOutcome {
	let started_at = Instant::now();
	let name = spec.name.to_string();
	let mut warnings = Vec::new();

	let connect_res = time::timeout(MCP_CONNECT_TIMEOUT, async {
		let conn = spawn_mcp(&spec).await?;
		let raw_tools = conn.tools().await.map_err(|e| -> crate::AnyError {
			format!("failed to fetch tools: {e}").into()
		})?;
		Ok::<_, crate::AnyError>((conn, raw_tools))
	})
	.await;

	let elapsed = started_at.elapsed();

	match connect_res {
		Ok(Ok((conn, raw_tools))) => {
			let mut tools = Vec::with_capacity(raw_tools.len());
			for tool in raw_tools {
				match DynamicTool::try_from(tool) {
					Ok(dyn_tool) => tools.push(dyn_tool),
					Err(err) => {
						warnings
							.push(format!("failed to register MCP tool from '{name}': {err}"));
					}
				}
			}
			if let Some(tx) = progress_tx {
				let _ = tx.send(McpBootEvent::Ready {
					name: name.clone(),
					tool_count: tools.len(),
					elapsed,
				});
			}
			ServerConnectOutcome {
				name,
				client: Some(conn),
				tools,
				warnings,
			}
		}
		Ok(Err(err)) => {
			warnings.push(format!("failed to start MCP server '{name}': {err}"));
			if let Some(tx) = progress_tx {
				let _ = tx.send(McpBootEvent::Failed {
					name: name.clone(),
					elapsed,
				});
			}
			ServerConnectOutcome {
				name,
				client: None,
				tools: Vec::new(),
				warnings,
			}
		}
		Err(_) => {
			warnings.push(format!(
				"MCP server '{name}' timed out after {}s during startup",
				MCP_CONNECT_TIMEOUT.as_secs()
			));
			if let Some(tx) = progress_tx {
				let _ = tx.send(McpBootEvent::Failed {
					name: name.clone(),
					elapsed,
				});
			}
			ServerConnectOutcome {
				name,
				client: None,
				tools: Vec::new(),
				warnings,
			}
		}
	}
}

/// Normalize a configured server name into a stable identifier for the
/// internal client/tool maps (safe for tool namespaces and lookups).
pub(crate) fn sanitize_id(raw: &str) -> String {
	let mut id = String::with_capacity(raw.len());
	for ch in raw.chars() {
		if ch.is_ascii_alphanumeric() {
			id.push(ch.to_ascii_lowercase());
		} else if !id.ends_with('_') {
			id.push('_');
		}
	}
	id.trim_matches('_').to_owned()
}

/// npm's runners are `.cmd` files on Windows, which only `cmd.exe` can start. For one of
/// those on Windows, that is `Some(("cmd.exe", ["/C", program]))`.
fn through_cmd(windows: bool, program: &str) -> Option<(&'static str, [&str; 2])> {
	(windows
		&& matches!(
			program,
			"npx" | "npm" | "pnpx" | "pnpm" | "yarn" | "yarnpkg"
		))
	.then_some(("cmd.exe", ["/C", program]))
}

async fn spawn_mcp(spec: &McpServerSpec) -> Result<McpConnection> {
	let parts: Vec<_> = spec.command.split_whitespace().collect();
	let Some((program, args)) = parts.split_first() else {
		return Err("MCP server command cannot be empty".into());
	};

	let mut proc = Command::new(program);
	// npm's runners are `.cmd` files on Windows, which only `cmd.exe` can start.
	if let Some((shell, lead)) = through_cmd(cfg!(windows), program) {
		proc = Command::new(shell);
		proc.args(lead);
	}
	proc.args(args);
	proc.envs(&spec.env);
	// Critical: a timed-out startup or dropped connection must kill its child
	// instead of leaking an orphaned MCP subprocess.
	proc.kill_on_drop(true);

	let (child, ..) = TokioChildProcess::builder(proc)
		.stderr(Stdio::null())
		.spawn()?;
	let client = ().serve(child).await?;
	Ok(McpConnection::new(client))
}

static SHARED_MCP_CATALOG: LazyLock<RwLock<BTreeMap<String, Vec<DynamicTool>>>> =
	LazyLock::new(|| RwLock::new(BTreeMap::new()));

/// Publish the connected MCP server → tools catalog so dynamic subagents and Mayor mode
/// can selectively expose only permitted MCP servers/tools without restarting child servers.
pub(crate) fn publish_shared_mcp_catalog(by_server: &BTreeMap<String, Vec<DynamicTool>>) {
	if let Ok(mut guard) = SHARED_MCP_CATALOG.write() {
		*guard = by_server.clone();
	}
}

pub(crate) fn clear_shared_mcp_catalog() {
	publish_shared_mcp_catalog(&BTreeMap::new());
}

/// Select cloned [`DynamicTool`] handles matching `selectors`.
///
/// Each selector in `selectors` may be:
/// - `"*"` / `"all"` → all connected MCP tools
/// - `"none"` / `""` → ignored
/// - An MCP server name/id (e.g. `"ddgs"`, `"sequential_thinking"`, `"time"`) → all tools from that server
/// - An exact MCP tool name (e.g. `"search_text"`, `"sequentialthinking"`) → that individual tool
pub(crate) fn select_mcp_tools(selectors: &[String]) -> Vec<DynamicTool> {
	if selectors.is_empty() {
		return Vec::new();
	}
	let Ok(catalog) = SHARED_MCP_CATALOG.read() else {
		return Vec::new();
	};
	select_from_catalog(&catalog, selectors)
}

/// Resolve MCP tool names matching `selectors` (used by Mayor `RequestPatch::active_tools`).
pub(crate) fn select_mcp_tool_names(selectors: &[String]) -> Vec<String> {
	select_mcp_tools(selectors)
		.into_iter()
		.map(|t| t.name().as_str().to_string())
		.collect()
}

static ROOT_MCP_EXPOSURE: LazyLock<RwLock<Vec<String>>> =
	LazyLock::new(|| RwLock::new(Vec::new()));

/// Set the configured root MCP exposure selectors.
pub(crate) fn set_root_mcp_exposure(exposure: Vec<String>) {
	if let Ok(mut guard) = ROOT_MCP_EXPOSURE.write() {
		*guard = exposure;
	}
}

/// Current root MCP exposure selectors (empty = legacy expose-all).
pub(crate) fn root_mcp_exposure() -> Vec<String> {
	ROOT_MCP_EXPOSURE
		.read()
		.map(|g| g.clone())
		.unwrap_or_default()
}

/// Return all MCP tool names currently registered across all connected servers in the catalog.
pub(crate) fn all_catalog_mcp_tool_names() -> Vec<String> {
	let Ok(catalog) = SHARED_MCP_CATALOG.read() else {
		return Vec::new();
	};
	catalog
		.values()
		.flatten()
		.map(|t| t.name().as_str().to_string())
		.collect()
}

/// Resolve MCP tools exposed at root according to `selectors`.
/// When `selectors` is empty, exposes all connected MCP tools (legacy expose-all).
pub(crate) fn root_exposed_mcp_tool_names(selectors: &[String]) -> Vec<String> {
	if selectors.is_empty() {
		all_catalog_mcp_tool_names()
	} else {
		select_mcp_tool_names(selectors)
	}
}

/// Validate selector names against an MCP catalog.
///
/// Accepted selectors:
/// - `"*"` or `"all"`
/// - `"none"` or `""`
/// - A server name in the catalog (e.g. `"ddgs"`, `"time"`)
/// - An exact tool name in the catalog (e.g. `"search_text"`)
///
/// Any unknown selector produces an error.
pub fn validate_mcp_selectors(
	selectors: &[String],
	catalog: &BTreeMap<String, Vec<DynamicTool>>,
) -> Result<()> {
	for raw in selectors {
		let trimmed = raw.trim();
		if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
			continue;
		}
		if trimmed == "*" || trimmed.eq_ignore_ascii_case("all") {
			continue;
		}
		let san = sanitize_id(trimmed);
		if !san.is_empty() && catalog.contains_key(&san) {
			continue;
		}
		let matches_tool = catalog
			.values()
			.flatten()
			.any(|t| t.name().as_str() == trimmed);
		if matches_tool {
			continue;
		}
		return Err(format!(
			"unknown root MCP selector `{trimmed}`: does not match any connected MCP server or tool name"
		)
		.into());
	}
	Ok(())
}

/// Validate root MCP selectors against the process-wide shared MCP catalog.
pub fn validate_root_mcp_selectors(selectors: &[String]) -> Result<()> {
	let catalog = SHARED_MCP_CATALOG
		.read()
		.map_err(|e| format!("catalog lock poisoned: {e}"))?;
	validate_mcp_selectors(selectors, &catalog)
}

/// Return `(tool_name, schema_bytes)` for all tools in the shared catalog.
pub(crate) fn catalog_mcp_schema_metrics() -> Vec<(String, usize)> {
	let Ok(catalog) = SHARED_MCP_CATALOG.read() else {
		return Vec::new();
	};
	let mut out = Vec::new();
	for tool in catalog.values().flatten() {
		let def = tool.definition();
		let bytes = crate::loop_v1::agent::prune::json_serialized_len(&def);
		out.push((def.name.to_string(), bytes));
	}
	out
}

fn select_from_catalog(
	catalog: &BTreeMap<String, Vec<DynamicTool>>,
	selectors: &[String],
) -> Vec<DynamicTool> {
	let mut include_all = false;
	let mut server_ids = std::collections::BTreeSet::new();
	let mut exact_tools = std::collections::BTreeSet::new();

	for raw in selectors {
		let trimmed = raw.trim();
		if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
			continue;
		}
		if trimmed == "*" || trimmed.eq_ignore_ascii_case("all") {
			include_all = true;
			break;
		}
		let san = sanitize_id(trimmed);
		if !san.is_empty() && catalog.contains_key(&san) {
			server_ids.insert(san);
		} else {
			exact_tools.insert(trimmed.to_string());
		}
	}

	let mut out = Vec::new();
	let mut seen = std::collections::BTreeSet::new();
	for (srv_id, tools) in catalog {
		let take_server = include_all || server_ids.contains(srv_id);
		for tool in tools {
			let tname = tool.name().as_str();
			if (take_server || exact_tools.contains(tname)) && seen.insert(tname.to_string()) {
				out.push(tool.clone());
			}
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	use crate::loop_v1::dotenv::Env;

	#[test]
	fn npm_runners_go_through_cmd_only_on_windows() {
		for runner in ["npx", "npm", "pnpx"] {
			assert_eq!(
				through_cmd(true, runner),
				Some(("cmd.exe", ["/C", runner])),
				"{runner}"
			);
		}
		// `uvx` and `bunx` are real executables there, and nothing changes elsewhere.
		assert_eq!(through_cmd(true, "uvx"), None);
		assert_eq!(through_cmd(true, "bunx"), None);
		assert_eq!(through_cmd(false, "npx"), None);
	}

	#[test]
	fn parses_disabled_servers_env_vars_and_defaults() {
		let src = r#"
			personal = "sk-test"
			or_url = "https://example.test/v1"

			[[mcp_servers]]
			name = "enabled"
			command = "mcp-enabled --flag"

			[mcp_servers.env]
			API_TOKEN = "secret-123"
			REGION = "eu-west"

			[[mcp_servers]]
			name = "off"
			command = "mcp-off"
			disabled = true
		"#;
		let env = Env::from_toml_str(src).unwrap();
		let servers = env.effective_mcp_servers();
		assert_eq!(servers.len(), 2);
		assert_eq!(servers[0].name, "enabled");
		assert_eq!(servers[0].command, "mcp-enabled --flag");
		assert!(!servers[0].disabled);
		assert_eq!(
			servers[0].env.get("API_TOKEN").map(String::as_str),
			Some("secret-123")
		);
		assert_eq!(
			servers[0].env.get("REGION").map(String::as_str),
			Some("eu-west")
		);
		assert!(servers[1].disabled);
		assert!(servers[1].env.is_empty());

		let defaults = Env::from_toml_str(
			r#"
			personal = "sk-test"
			or_url = "https://example.test/v1"
			"#,
		)
		.unwrap();
		assert_eq!(defaults.effective_mcp_servers(), DEFAULT_MCP_SERVERS);
		assert!(
			defaults
				.effective_mcp_servers()
				.iter()
				.all(|s| !s.disabled && s.env.is_empty())
		);

		let disabled_all = Env::from_toml_str(
			r#"
			personal = "sk-test"
			or_url = "https://example.test/v1"
			mcp_servers = []
			"#,
		)
		.unwrap();
		assert!(disabled_all.effective_mcp_servers().is_empty());
	}

	#[test]
	fn sanitize_id_collapses_separators_and_trims_punctuation() {
		assert_eq!(sanitize_id("  Foo.Bar--BAZ  "), "foo_bar_baz");
		assert_eq!(sanitize_id("a__b___c"), "a_b_c");
		assert_eq!(sanitize_id("!!! leading/trailing ???"), "leading_trailing");
		assert_eq!(sanitize_id("_already_ok_123_"), "already_ok_123");
		assert_eq!(sanitize_id("***"), "");
	}

	#[tokio::test]
	async fn shutdown_empty_registry_completes_immediately() {
		let hub = McpHub {
			tools: Vec::new(),
			tools_by_server: BTreeMap::new(),
			connected: Vec::new(),
			warnings: Vec::new(),
			clients: BTreeMap::new(),
		};
		let stalled = time::timeout(Duration::from_millis(500), hub.shutdown())
			.await
			.expect("empty shutdown must not hang");
		assert!(stalled.is_empty());
	}

	#[tokio::test]
	async fn empty_specs_produce_clean_empty_hub() {
		let hub = McpHub::connect(&[], None).await;
		assert!(hub.tools.is_empty());
		assert!(hub.connected.is_empty());
		assert!(hub.warnings.is_empty());
	}

	#[tokio::test]
	async fn invalid_command_emits_failed_event_and_records_warning() {
		let (tx, mut rx) = mpsc::unbounded_channel();
		let specs = [McpServerSpec::new_static("missing", "")];
		let hub = McpHub::connect(&specs, Some(tx)).await;
		assert!(hub.connected.is_empty());
		assert_eq!(hub.warnings.len(), 1);
		assert!(matches!(
			rx.try_recv(),
			Ok(McpBootEvent::Failed { ref name, .. }) if name == "missing"
		));
	}

	#[tokio::test]
	async fn concurrent_invalid_commands_fail_independently() {
		let disabled = McpServerSpec {
			name: Cow::Borrowed("off"),
			command: Cow::Borrowed("definitely-missing-mcp-binary-off"),
			disabled: true,
			env: BTreeMap::new(),
		};
		let specs = [
			McpServerSpec::new_static("missing-a", "definitely-missing-mcp-binary-a"),
			McpServerSpec::new_static("missing-b", "definitely-missing-mcp-binary-b"),
			McpServerSpec::new_static("empty", ""),
			disabled,
		];
		let (tx, mut rx) = mpsc::unbounded_channel();
		let hub = McpHub::connect(&specs, Some(tx)).await;
		assert!(hub.clients.is_empty());
		assert!(hub.connected.is_empty());
		assert!(hub.tools.is_empty());
		assert_eq!(hub.warnings.len(), 3);

		let mut failed = Vec::new();
		while let Ok(event) = rx.try_recv() {
			match event {
				McpBootEvent::Failed { name, .. } => failed.push(name),
				McpBootEvent::Ready { .. } => panic!("invalid command reported ready"),
			}
		}
		failed.sort();
		assert_eq!(failed, ["empty", "missing-a", "missing-b"]);
		assert!(hub.shutdown().await.is_empty());
	}

	#[test]
	fn browser_command_exposes_full_cdp_tool_catalog() {
		let command = &DEFAULT_MCP_SERVERS
			.iter()
			.find(|spec| spec.name == "cdp")
			.expect("built-in CDP MCP server")
			.command;
		assert!(!command.contains("--slim"));
		assert!(command.contains("--no-usage-statistics"));
	}
}
