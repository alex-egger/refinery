use super::*;
use refinery_base::ModelSpec;
use refinery_base::{Group, PermissionClass, SHELL, class_of, spec::DEFAULT_MCP_SERVERS};
use refinery_base::{OrchestratorMode, SwarmConfig};
use refinery_mcp::McpServerSpec;
use refinery_tools::permissions::{Rule, answer, forget, rule_for};
use refinery_tools::workspace;

fn tool_names(role: &str) -> Vec<String> {
	build_subagent_tool_server(role)
		.snapshot()
		.names()
		.map(str::to_string)
		.collect()
}

fn tool_names_at(role: &str, depth: usize, max_depth: usize) -> Vec<String> {
	build_subagent_tool_server_at(role, depth, max_depth)
		.snapshot()
		.names()
		.map(str::to_string)
		.collect()
}

/// A tool on the catalog that the active list leaves out costs nothing: its schema is counted
/// for the tools active and for no other, and an active one for exactly its bytes.
#[test]
fn root_mcp_hidden_schemas_contribute_zero() {
	let metrics = [
		("get_current_time".to_string(), 120),
		("search_text".to_string(), 90),
		("search_news".to_string(), 90),
	];
	// A root list that leaves the `time` server active and withholds both tools of `ddgs`.
	let active = ["read_file".to_string(), "get_current_time".to_string()];
	let cost = estimate_cost_over(&active, &metrics);
	assert_eq!(cost.mcp_active_count, 1);
	assert_eq!(cost.mcp_withheld_count, 2);
	assert_eq!(cost.mcp_schema_bytes, 120);
	assert_eq!(cost.mcp_schema_tokens, 30);
	assert_eq!(cost.native_active_count, 1);
	assert_eq!(cost.total_active_count, cost.native_active_count + 1);
	assert_eq!(cost.total_schema_bytes, cost.native_schema_bytes + 120);
}

#[test]
fn budget_soft_landing_narrows_active_tools_to_empty() {
	let empty_tools: Vec<String> = Vec::new();
	let cost = estimate_active_tools_schema_cost(&empty_tools);
	assert_eq!(cost.total_active_count, 0);
	assert_eq!(cost.total_schema_bytes, 0);
	assert_eq!(cost.total_schema_tokens, 0);
}

#[test]
fn outside_a_git_repository_nothing_that_needs_git_is_offered() {
	let kimi = ModelSpec::Kimi;
	let swarm = SwarmConfig::default();
	// No MCP tool reaches this root whatever another test has connected at the same moment: an
	// empty selector would expose every tool in the shared catalog.
	let no_mcp = ["none".to_string()];
	for mode in [OrchestratorMode::Standard, OrchestratorMode::Mayor] {
		let with_git = root_tools(mode, &swarm, &no_mcp, &kimi, true, true);
		let without = root_tools(mode, &swarm, &no_mcp, &kimi, false, true);
		let needed: Vec<&str> = GIT_REQUIRED_TOOL_NAMES
			.iter()
			.copied()
			.filter(|name| with_git.iter().any(|tool| tool == name))
			.collect();
		assert!(!needed.is_empty());
		for name in &needed {
			assert!(!without.iter().any(|tool| tool == name), "{mode:?} {name}");
		}
		// Nothing else goes with them.
		assert_eq!(with_git.len() - without.len(), needed.len());
		assert!(without.iter().any(|tool| tool == "read_file"));
	}
	// The model on this machine has its eight tools either way.
	let local = root_tools(
		OrchestratorMode::Standard,
		&swarm,
		&no_mcp,
		&ModelSpec::Local,
		true,
		true,
	);
	assert_eq!(local.len(), 8);
	assert_eq!(
		local,
		root_tools(
			OrchestratorMode::Standard,
			&swarm,
			&no_mcp,
			&ModelSpec::Local,
			false,
			true
		)
	);
	// On a machine with no build of the image engine and no cloud model, seven: the tool
	// would only fail, so it is not offered.
	let none = root_tools(
		OrchestratorMode::Standard,
		&swarm,
		&no_mcp,
		&ModelSpec::Local,
		true,
		false,
	);
	assert_eq!(none.len(), 7);
	assert!(!none.iter().any(|tool| tool == "image_gen"));
}

#[test]
fn commit_host_patch_is_root_only_and_counted() {
	let root_names: Vec<String> = root_tool_server(Vec::new())
		.snapshot()
		.names()
		.map(str::to_string)
		.collect();
	assert_eq!(ROOT_NATIVE_TOOL_NAMES.len(), NATIVE_TOOL_COUNT);
	assert_eq!(root_names.len(), NATIVE_TOOL_COUNT);
	assert!(root_names.iter().any(|name| name == "commit_host_patch"));
	assert!(native_tool_schema_bytes("commit_host_patch").is_some_and(|bytes| bytes < 4000));

	let standard =
		root_allowed_tool_names(OrchestratorMode::Standard, &SwarmConfig::default(), &[]);
	assert!(standard.iter().any(|name| name == "commit_host_patch"));

	let mayor = root_allowed_tool_names(OrchestratorMode::Mayor, &SwarmConfig::default(), &[]);
	assert!(!mayor.iter().any(|name| name == "commit_host_patch"));
	assert!(!MAYOR_NATIVE_TOOL_NAMES.contains(&"commit_host_patch"));

	for role in std::iter::once("engineer").chain(
		refinery_base::role_launch::CANONICAL_ROLE_NAMES
			.iter()
			.copied(),
	) {
		assert!(
			!tool_names(role)
				.iter()
				.any(|name| name == "commit_host_patch"),
			"{role} must not receive host commit tool"
		);
	}
}

#[test]
fn engineer_aliases_and_canonical_polecat_get_write_tools() {
	for role in ["engineer", " ENGINEER ", "worker", "impl", "polecat"] {
		let names = tool_names(role);
		for write_tool in [
			"write_file",
			"patch_lines",
			"refactor_rename",
			"cargo_verify",
			"workspace_diff",
		] {
			assert!(
				names.iter().any(|n| n == write_tool),
				"{role} missing {write_tool}"
			);
		}
		assert!(!names.iter().any(|n| n == "delegate_task"));
		assert!(!names.iter().any(|n| n == "swarm_orchestrate"));
	}
}

#[test]
fn lead_roles_get_lead_orchestration_tools() {
	for role in ["convoy_lead", "rig_lead", "lead", "architect"] {
		let names = tool_names(role);
		for lead_tool in ["delegate_task", "swarm_orchestrate", "read_file"] {
			assert!(
				names.iter().any(|n| n == lead_tool),
				"{role} missing {lead_tool}"
			);
		}
		assert!(!names.iter().any(|n| n == "write_file"));
		assert!(!names.iter().any(|n| n == "patch_lines"));
	}
}

#[test]
fn research_stays_read_only() {
	let names = tool_names("research");
	for read_tool in [
		"read_file",
		"code_context",
		"read_directory",
		"grep",
		"find_symbol",
		"pdf_read",
	] {
		assert!(
			names.iter().any(|n| n == read_tool),
			"research missing {read_tool}"
		);
	}
	for forbidden in [
		"write_file",
		"patch_lines",
		"delegate_task",
		"swarm_orchestrate",
	] {
		assert!(
			!names.iter().any(|n| n == forbidden),
			"research got {forbidden}"
		);
	}
}
/// Worker escalation is mounted on every child sandbox, never on the host server.
#[test]
fn all_swarm_worker_roles_get_escalate_blocker() {
	for role in std::iter::once("engineer").chain(
		refinery_base::role_launch::CANONICAL_ROLE_NAMES
			.iter()
			.copied(),
	) {
		let names = tool_names(role);
		assert!(
			names.iter().any(|n| n == "escalate_blocker"),
			"{role} missing escalate_blocker"
		);
	}
}

#[test]
fn max_depth_leads_lose_delegation_and_get_research_sandbox() {
	for role in [
		"rig_lead",
		"rig-lead",
		"epic_lead",
		"architect",
		"convoy_lead",
		"convoy-lead",
		"lead",
		"planner",
	] {
		let names = tool_names_at(role, 4, 4);
		for forbidden in [
			"delegate_task",
			"swarm_orchestrate",
			"write_file",
			"patch_lines",
			"cargo_verify",
		] {
			assert!(
				!names.iter().any(|n| n == forbidden),
				"max-depth {role} must not receive {forbidden}"
			);
		}
		for required in [
			"read_file",
			"read_directory",
			"grep",
			"find_symbol",
			"pdf_read",
			"escalate_blocker",
		] {
			assert!(
				names.iter().any(|n| n == required),
				"max-depth {role} missing {required}"
			);
		}
	}
}

#[test]
fn below_depth_leads_keep_orchestration_tools() {
	for role in ["rig_lead", "architect", "convoy_lead", "lead"] {
		let names = tool_names_at(role, 3, 4);
		for required in ["delegate_task", "swarm_orchestrate", "read_file"] {
			assert!(
				names.iter().any(|n| n == required),
				"below-depth {role} missing {required}"
			);
		}
	}
}

#[test]
fn max_depth_demotion_does_not_take_write_tools_from_polecats() {
	for role in ["polecat", "engineer", "worker", "impl"] {
		let names = tool_names_at(role, 4, 4);
		for required in ["write_file", "patch_lines", "cargo_verify"] {
			assert!(
				names.iter().any(|n| n == required),
				"max-depth {role} missing {required}"
			);
		}
	}
	let research = tool_names_at("research", 4, 4);
	for forbidden in ["write_file", "patch_lines", "delegate_task"] {
		assert!(
			!research.iter().any(|n| n == forbidden),
			"max-depth research got {forbidden}"
		);
	}
}

#[tokio::test]
async fn task_local_depth_drives_registry_gate() {
	let maxed =
		workspace::with_task_workspace(workspace::SwarmTaskContext::new_root(4, 4), async {
			tool_names("rig_lead")
		})
		.await;
	assert!(!maxed.iter().any(|n| n == "delegate_task"));
	assert!(!maxed.iter().any(|n| n == "swarm_orchestrate"));
	assert!(maxed.iter().any(|n| n == "escalate_blocker"));

	let below =
		workspace::with_task_workspace(workspace::SwarmTaskContext::new_root(3, 4), async {
			tool_names("rig_lead")
		})
		.await;
	assert!(below.iter().any(|n| n == "delegate_task"));
}

#[tokio::test]
async fn task_local_autonomy_drives_registry_gate() {
	use refinery_swarm::contract::AutonomyEnvelope;

	let no_delegate = AutonomyEnvelope {
		may_delegate: false,
		..AutonomyEnvelope::default()
	};
	let forbidding = workspace::with_task_workspace(
		workspace::SwarmTaskContext::new_root(1, 4).with_autonomy(no_delegate),
		async { tool_names("convoy_lead") },
	)
	.await;
	for forbidden in ["delegate_task", "swarm_orchestrate", "write_file"] {
		assert!(
			!forbidding.iter().any(|name| name == forbidden),
			"non-delegating lead still got {forbidden}"
		);
	}
	for required in ["read_file", "read_directory", "grep", "escalate_blocker"] {
		assert!(
			forbidding.iter().any(|name| name == required),
			"missing {required}"
		);
	}

	// No envelope means legacy behavior: a lead below the depth ceiling can delegate.
	let legacy =
		workspace::with_task_workspace(workspace::SwarmTaskContext::new_root(1, 4), async {
			tool_names("convoy_lead")
		})
		.await;
	assert!(legacy.iter().any(|name| name == "delegate_task"));
}

#[tokio::test]
async fn lazy_mcp_defers_spawn_and_discovers_failures_on_demand() {
	let specs = vec![McpServerSpec::new_static(
		"lazy_missing",
		"refinery-definitely-missing-mcp-command --serve",
	)];
	let mut registry = ToolRegistry::new_lazy(&specs);
	assert!(registry.warnings.is_empty());
	assert!(registry.mcp_connected.is_empty());
	assert_eq!(
		registry.server.snapshot().names().count(),
		ROOT_NATIVE_TOOL_NAMES.len(),
	);

	let summary = registry.discover_mcp("*").await.unwrap();
	assert_eq!(summary.attempted, 1);
	assert_eq!(summary.connected, 0);
	assert_eq!(summary.tools, 0);
	assert_eq!(registry.warnings.len(), 1);
	assert!(registry.warnings[0].contains("lazy_missing"));
	assert!(registry.discover_mcp("unknown").await.is_err());
	// A server that never came up is listed as off, and cannot be switched off again.
	assert_eq!(registry.mcp_stopped(), vec!["lazy_missing".to_string()]);
	assert!(registry.forget_mcp("lazy_missing").await.is_err());
	registry.rebuild_root_server();
	assert_eq!(
		registry.server.snapshot().names().count(),
		ROOT_NATIVE_TOOL_NAMES.len()
	);
	assert!(registry.shutdown().await.is_empty());
}

/// The smallest stdio MCP server: one tool, newline-delimited JSON-RPC, no notifications.
#[cfg(unix)]
const ECHO_MCP: &str = r#"import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    if method == "initialize":
        result = {"protocolVersion": msg["params"]["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "echo", "version": "0"}}
    elif method == "tools/list":
        result = {"tools": [{"name": "echo", "description": "Echoes its text", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}}]}
    elif method is None or "id" not in msg:
        continue
    else:
        result = {}
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}) + "\n")
    sys.stdout.flush()
"#;

#[tokio::test]
#[cfg(unix)]
async fn a_server_can_be_switched_off_once_it_is_on() {
	let dir = std::env::temp_dir().join(format!("refinery-mcp-off-{}", std::process::id()));
	std::fs::create_dir_all(&dir).unwrap();
	std::fs::write(dir.join("echo_mcp.py"), ECHO_MCP).unwrap();
	let command: &'static str =
		Box::leak(format!("python3 {}", dir.join("echo_mcp.py").display()).into_boxed_str());
	let specs = vec![McpServerSpec::new_static("echo", command)];
	let mut registry = ToolRegistry::new_lazy(&specs);
	assert_eq!(registry.mcp_stopped(), vec!["echo".to_string()]);

	let summary = registry.discover_mcp("echo").await.unwrap();
	assert_eq!(
		(summary.connected, summary.tools),
		(1, 1),
		"{:?}",
		registry.warnings
	);
	assert!(registry.mcp_stopped().is_empty());
	registry.rebuild_root_server();
	assert!(
		registry
			.server
			.snapshot()
			.names()
			.any(|name| name.contains("echo"))
	);

	let off = registry.forget_mcp("echo").await.unwrap();
	assert_eq!(off.stopped, vec!["echo".to_string()]);
	assert!(off.stalled.is_empty(), "{:?}", off.stalled);
	assert!(registry.mcp_tools_by_server.is_empty() && registry.clients.is_empty());
	assert_eq!(registry.mcp_stopped(), vec!["echo".to_string()]);
	assert!(registry.forget_mcp("echo").await.is_err());
	registry.shutdown().await;

	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn servers_on_and_off_are_listed_apart() {
	let mut registry = ToolRegistry::new_lazy(DEFAULT_MCP_SERVERS);
	let off = registry.mcp_stopped();
	assert_eq!(off.len(), DEFAULT_MCP_SERVERS.len());
	assert!(off.contains(&"ddgs".to_string()) && off.contains(&"cdp".to_string()));
	// Connected servers leave the off list, whichever way their names are spelled.
	registry.mcp_connected.push(("CDP".into(), 0));
	assert!(!registry.mcp_stopped().contains(&"cdp".to_string()));
	registry.mcp_connected.clear();
	registry.mcp_specs[0].disabled = true;
	assert!(!registry.mcp_stopped().contains(&"ddgs".to_string()));
}

/// The new shape: the counts and every native tool on the list have a schema size and a
/// mount. The list's markers say where each tool mounts: `escalate_blocker` is mounted at
/// the root and in the packs since the mayor's prompt began naming it, the three a pack never
/// names are mounted at the root alone, and nothing is pack-only, exactly as at base.
#[test]
fn every_listed_native_tool_has_a_size_and_the_markers_say_where_it_mounts() {
	assert_eq!(NATIVE_TOOL_COUNT, 81);
	assert_eq!(NATIVE_TOOL_SCHEMA_BYTES.len(), 81);
	assert_eq!(root_tool_server(Vec::new()).snapshot().names().count(), 81);
	for name in ROOT_NATIVE_TOOL_NAMES {
		assert!(
			native_tool_schema_bytes(name).is_some(),
			"{name} has no schema size"
		);
	}
	assert!(ROOT_NATIVE_TOOL_NAMES.contains(&"escalate_blocker"));

	const ROOT_ONLY: [&str; 3] = ["commit_host_patch", "remember", "image_gen"];
	let pack_mountable: &[&str] = native_tools!(pack_names, _, _);
	assert_eq!(pack_mountable.len(), 78);
	for name in &ROOT_ONLY {
		assert!(!pack_mountable.contains(name), "{name} has a mount arm");
		assert!(ROOT_NATIVE_TOOL_NAMES.contains(name));
	}
	for name in ROOT_NATIVE_TOOL_NAMES {
		assert_eq!(
			pack_mountable.contains(name),
			!ROOT_ONLY.contains(name),
			"{name}'s mount arm disagrees with the list"
		);
	}
	assert!(pack_mountable.contains(&"escalate_blocker"));
}

#[test]
fn every_tool_of_ours_has_a_class() {
	let mut unclassified = Vec::new();
	for name in ROOT_NATIVE_TOOL_NAMES.iter().copied() {
		if class_of(name).is_none() {
			unclassified.push(name);
		}
	}
	assert!(unclassified.is_empty(), "{unclassified:?}");
	assert_eq!(class_of(SHELL), Some(PermissionClass::Run));
	assert_eq!(class_of("some_mcp_tool"), None);
}

/// The answers of this run are one table for the whole process, so the tests that change it
/// take turns.
static TAKE_TURNS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn turn() -> std::sync::MutexGuard<'static, ()> {
	TAKE_TURNS.lock().unwrap_or_else(|error| error.into_inner())
}

#[test]
fn an_answer_for_everything_leaves_the_shell_alone() {
	let _turn = turn();
	answer(&Group::All, Rule::Allow);
	for name in ROOT_NATIVE_TOOL_NAMES.iter().copied() {
		let class = class_of(name).unwrap();
		if name == SHELL {
			assert_eq!(rule_for(name, class), Rule::Ask, "the shell always asks");
		} else {
			assert_eq!(rule_for(name, class), Rule::Allow, "{name}");
		}
	}
	assert_eq!(
		rule_for("an_mcp_tool", PermissionClass::Write),
		Rule::Allow,
		"an unknown tool shares the write answer"
	);
	forget(&Group::All);
	assert_eq!(rule_for("write_file", PermissionClass::Write), Rule::Ask);
}

/// The names the packs and the ceilings are written from are the names of the tools the root
/// server mounts, in the same order. The list is written twice, once by type here and once by
/// name in the toolpack, so that nothing below the registry has to know a tool's type; this is
/// what holds the two together.
#[test]
fn the_names_the_packs_are_written_from_are_the_tools_the_root_mounts() {
	assert_eq!(ROOT_MOUNT_ORDER, refinery_toolpack::ROOT_NATIVE_TOOL_NAMES);
}

use refinery_base::SwarmRole;
use refinery_swarm::delegate;
use refinery_swarm::{EscalateBlocker, orchestrate::SwarmOrchestrate};
use refinery_toolpack::{CompiledToolPack, ToolPackRequest, compile};
use refinery_tools::{
	code_context, find_symbol, fs_read, grep, ooda, outline, pdf, scratchpad, web,
};

fn pack(role: &str, depth: usize, max_depth: usize) -> CompiledToolPack {
	compile(&ToolPackRequest::new(role, depth, max_depth))
}

/// The names of the server a pack mounts, in the order it mounted them.
fn snapshot_names(pack: &CompiledToolPack) -> Vec<String> {
	let mut server = ToolServer::new();
	for name in pack.names {
		server = mount_tool(server, name);
	}
	server
		.run()
		.snapshot()
		.names()
		.map(str::to_string)
		.collect()
}

fn compiled_names(pack: &CompiledToolPack) -> Vec<String> {
	pack.names.iter().map(|name| (*name).to_string()).collect()
}

#[test]
fn compiled_names_match_server_snapshot_for_each_kind() {
	for role in SwarmRole::EVERY {
		let compiled = pack(role.as_str(), 1, 4);
		assert_eq!(compiled_names(&compiled), snapshot_names(&compiled));
	}
	// The lead's order is pinned by a list of its tools: it was the first pack, and its prompt
	// names them in this order.
	use rig::tool::Tool;
	let lead = [
		fs_read::ReadDirectory::NAME,
		fs_read::ReadFile::NAME,
		scratchpad::Scratchpad::NAME,
		ooda::Ooda::NAME,
		refinery_memory::Recall::NAME,
		refinery_swarm::board::Post::NAME,
		refinery_swarm::board::BoardTool::NAME,
		outline::FileOutline::NAME,
		code_context::CodeContext::NAME,
		grep::Grep::NAME,
		find_symbol::FindSymbol::NAME,
		delegate::DelegateTask::NAME,
		SwarmOrchestrate::NAME,
		refinery_swarm::board::AskWorker::NAME,
		EscalateBlocker::NAME,
		web::WebFetch::NAME,
		web::DocsSearch::NAME,
		pdf::PdfRead::NAME,
	];
	assert_eq!(compiled_names(&pack("lead", 1, 4)), lead);
}
