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
