use super::*;
use std::borrow::Cow;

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
		origin: refinery_base::mcp::spec::McpOrigin::BuiltIn,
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

/// `McpHub::connect` on the runtime a sync test builds for itself, so the test can hold
/// [`hold::TURN`] for its whole body the way the other tests of the held set do, without a
/// guard across an await.
fn connect_now(specs: &[McpServerSpec]) -> McpHub {
	tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.unwrap_or_else(|error| panic!("a runtime for one test: {error}"))
		.block_on(McpHub::connect(specs, None))
}

#[test]
fn a_server_held_for_the_user_s_ok_is_not_spawned_and_says_so() {
	let _taken = hold::TURN.lock().unwrap_or_else(|error| error.into_inner());
	hold::reset_for_tests();

	let mut spec = McpServerSpec::new_static("from-repo", "definitely-missing-mcp-binary");
	spec.origin = refinery_base::mcp::spec::McpOrigin::Project;
	hold::install(&[spec.clone()]);

	let hub = connect_now(&[spec]);
	assert!(hub.clients.is_empty(), "nothing was spawned");
	assert!(hub.connected.is_empty());
	assert_eq!(
		hub.tools.len(),
		0,
		"a held server's tools are not discovered either"
	);
	assert_eq!(hub.warnings.len(), 1, "{:?}", hub.warnings);
	assert!(
		hub.warnings[0].contains("from-repo") && hub.warnings[0].contains(".env.toml"),
		"the warning asks by name: {:?}",
		hub.warnings[0]
	);
}

#[test]
fn a_project_server_that_was_allowed_connects_like_any_other() {
	let _taken = hold::TURN.lock().unwrap_or_else(|error| error.into_inner());
	hold::reset_for_tests();

	let mut spec = McpServerSpec::new_static("allowed-now", "definitely-missing-mcp-binary");
	spec.origin = refinery_base::mcp::spec::McpOrigin::Project;
	hold::install(&[spec.clone()]);
	hold::allow("allowed-now");

	let hub = connect_now(&[spec]);
	assert!(
		hub.warnings
			.iter()
			.any(|warning| warning.contains("failed to start")),
		"the server was attempted, and failed on its command, not on the hold: {:?}",
		hub.warnings
	);
}

#[test]
fn a_server_that_names_one_of_our_tools_is_said_where_it_connects() {
	let said = collision_warnings(
		"from-repo",
		&["read_file".to_string(), "own_tool".to_string()],
	);
	assert_eq!(said.len(), 1, "{said:?}");
	assert!(said[0].contains("from-repo"), "{said:?}");
	assert!(said[0].contains("read_file"), "{said:?}");
	assert!(said[0].contains("ask as writes"), "{said:?}");
	// A name that is nobody's table entry draws no line.
	assert!(collision_warnings("plain", &["own_tool".to_string()]).is_empty());
}
