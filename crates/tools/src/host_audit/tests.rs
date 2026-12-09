use super::*;

#[tokio::test]
async fn an_unknown_action_names_the_ones_it_does() {
	let refused = host_audit_in(
		&HostAuditArgs {
			action: "clean".to_string(),
			days: None,
		},
		1_796_522_580,
	)
	.await
	.expect_err("unknown action");
	assert!(
		refused.to_string().contains(
			"action is listeners, processes, persistence, accounts, boot, logins, changes, \
				 trust, packages or summary, not \"clean\""
		),
		"{refused}"
	);
}

#[test]
fn every_platform_names_a_shell_command_for_every_action() {
	for action in ACTIONS {
		let said = platform_sentence(action);
		assert!(
			said.contains("through the `shell` tool"),
			"{action}: {said}"
		);
	}
}

/// Live smoke, run by hand, twice at most. It reads the machine it runs on: the socket
/// tables and the quick layers, both read-only and both written to print no secret. It
/// prints the counts and the last lines, not the listing.
/// `cargo test --locked --offline --lib -- --ignored host_audit --nocapture`
#[tokio::test]
#[ignore = "reads the machine it runs on; run by hand, listeners and summary only"]
async fn live_host_audit() {
	let now = common::now();
	for action in ["listeners", "summary"] {
		let started = std::time::Instant::now();
		let said = host_audit_in(
			&HostAuditArgs {
				action: action.to_string(),
				days: None,
			},
			now,
		)
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		let rows = said.lines().count();
		let last: Vec<&str> = said.lines().rev().take(3).collect();
		eprintln!(
			"--- {action}: {rows} lines in {:?}; last lines:\n{}",
			started.elapsed(),
			last.iter().rev().cloned().collect::<Vec<_>>().join("\n")
		);
	}
}
