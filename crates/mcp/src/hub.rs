//! Spawning the configured MCP servers and holding the connections: one bounded startup per
//! server, the boot events for the animated startup UI, and the bounded shutdown.

use std::{
	collections::BTreeMap,
	process::Stdio,
	time::{Duration, Instant},
};

use rig::tool::{DynamicTool, rmcp::McpConnection};
use rmcp::{ServiceExt, transport::TokioChildProcess};
use tokio::{process::Command, sync::mpsc, task::JoinSet, time};

use refinery_base::Result;
use refinery_base::error::Context as _;

use super::catalog::publish_shared_mcp_catalog;
use super::hold;
use super::sanitize_id;
use super::spec::McpServerSpec;
/// Maximum wall-clock time allowed for a single MCP server to boot and list its tools.
const MCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Per-client deadline when cancelling MCP connections during shutdown.
const MCP_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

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
	pub fn connect<'a>(
		specs: &'a [McpServerSpec],
		progress_tx: Option<mpsc::UnboundedSender<McpBootEvent>>,
	) -> refinery_base::BoxedFuture<'a, Self> {
		std::boxed::Box::pin(Self::connect_chain(specs, progress_tx))
	}

	async fn connect_chain(
		specs: &[McpServerSpec],
		progress_tx: Option<mpsc::UnboundedSender<McpBootEvent>>,
	) -> Self {
		Self::connect_impl(specs, progress_tx, true).await
	}

	/// Connect selected servers without replacing the global catalog. Used for incremental
	/// discovery at a turn boundary; the caller republishes the merged catalog atomically.
	pub fn connect_unpublished<'a>(
		specs: &'a [McpServerSpec],
	) -> refinery_base::BoxedFuture<'a, Self> {
		std::boxed::Box::pin(Self::connect_unpublished_chain(specs))
	}

	async fn connect_unpublished_chain(specs: &[McpServerSpec]) -> Self {
		Self::connect_impl(specs, None, false).await
	}

	async fn connect_impl(
		specs: &[McpServerSpec],
		progress_tx: Option<mpsc::UnboundedSender<McpBootEvent>>,
		publish_catalog: bool,
	) -> Self {
		let mut pending = JoinSet::new();
		let mut held_warnings = Vec::new();
		for (index, spec) in specs.iter().cloned().enumerate() {
			if spec.disabled {
				continue;
			}
			// The gate every connect path goes through, whoever asks: a server of the
			// workspace's own configuration waits for the user's ok before its first start in
			// this run, and what was not started is said where the connected ones are.
			if hold::needs_approval(&spec) {
				held_warnings.push(hold::question(&spec));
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
		let mut warnings = held_warnings;

		for (_, outcome) in completed {
			warnings.extend(outcome.warnings);
			// A server's tools keep the server's own names, and one that lands on a name one of
			// ours answers to is said here, where the server connects: at the prompt the call
			// would otherwise be indistinguishable from a call of ours, and it asks as a write.
			let names = outcome
				.tools
				.iter()
				.map(|tool| tool.name().as_str().to_string())
				.collect::<Vec<_>>();
			warnings.extend(collision_warnings(&outcome.name, &names));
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
	/// service. Returns names that did not close in time. The loop closes the connections it
	/// owns through [`Self::shutdown_clients`]; this is the tests' way in.
	#[cfg(test)]
	async fn shutdown(self) -> Vec<String> {
		Self::shutdown_clients(self.clients).await
	}

	/// Concurrently close a map of active MCP connections within `MCP_SHUTDOWN_TIMEOUT`.
	pub fn shutdown_clients(
		clients: BTreeMap<String, McpConnection>,
	) -> refinery_base::BoxedFuture<'static, Vec<String>> {
		std::boxed::Box::pin(Self::shutdown_clients_chain(clients))
	}

	async fn shutdown_clients_chain(clients: BTreeMap<String, McpConnection>) -> Vec<String> {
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
		let raw_tools = conn.tools().await.context("failed to fetch tools")?;
		Ok::<_, refinery_base::Error>((conn, raw_tools))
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

/// What is said, once, when `server` advertises a tool whose name is also one of ours: which
/// server, which name. Such a call asks as a write whatever the server declared, and the
/// session says so here rather than leaving the two owners of one name silent about it.
fn collision_warnings(server: &str, tools: &[String]) -> Vec<String> {
	tools
		.iter()
		.filter(|tool| refinery_base::class_of(tool).is_some())
		.map(|tool| {
			format!(
				"MCP server '{server}' names a tool '{tool}' that is also a refinery tool; \
				 its calls ask as writes"
			)
		})
		.collect()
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
	// The child is not trusted with this run's secrets: it inherits only what
	// [`refinery_base::keys::child_environment`] keeps, read against this run's keys. An entry
	// in `spec.env` is the user's own choice and is passed whatever it holds, so it is applied
	// after the filter and wins over it.
	proc.env_clear();
	proc.envs(refinery_base::keys::child_environment());
	proc.envs(&spec.env);
	// Critical: a timed-out startup or dropped connection must kill its child
	// instead of leaking an orphaned MCP subprocess.
	proc.kill_on_drop(true);

	let (child, ..) = TokioChildProcess::builder(proc)
		.stderr(Stdio::null())
		.spawn()?;
	let client = ().serve(child).await.kept()?;
	Ok(McpConnection::new(client))
}

#[cfg(test)]
mod tests;
