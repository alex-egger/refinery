use super::*;

fn shell(command: &str) -> ApprovalSubject {
	ApprovalSubject::Shell {
		command: command.into(),
		cwd: ".".into(),
		timeout_secs: 10,
	}
}

fn tool(name: &str, summary: &str) -> ApprovalSubject {
	ApprovalSubject::Tool {
		name: name.into(),
		class: PermissionClass::Read,
		summary: summary.into(),
	}
}

fn request(id: u64, session_id: u64, subject: ApprovalSubject) -> ApprovalRequest {
	ApprovalRequest {
		id,
		session_id,
		subject,
		since: Instant::now(),
	}
}

#[test]
fn listener_and_subscriber_are_both_required() {
	let broker = Broker::new();
	assert!(broker.request(1, shell("true")).is_err());
	broker.set_listener(true);
	assert!(broker.request(1, shell("true")).is_err());
	let _receiver = broker.subscribe();
	assert!(broker.request(1, shell("true")).is_ok());
}

#[tokio::test]
async fn resolution_is_session_scoped_and_one_shot() {
	let broker = Broker::new();
	let _receiver = broker.subscribe();
	broker.set_listener(true);
	let wait = broker.request(7, shell("printf ok")).unwrap();
	let id = broker.pending()[0].id;
	assert!(
		broker
			.inner
			.resolve(8, id, ApprovalDecision::Approved, None)
			.is_err()
	);
	broker
		.inner
		.resolve(7, id, ApprovalDecision::Approved, None)
		.unwrap();
	assert!(
		broker
			.inner
			.resolve(7, id, ApprovalDecision::Denied, None)
			.is_err()
	);
	assert_eq!(
		wait.wait().await.unwrap().decision,
		ApprovalDecision::Approved
	);
}

#[test]
fn dropping_wait_expires_request() {
	let broker = Broker::new();
	let mut receiver = broker.subscribe();
	broker.set_listener(true);
	let wait = broker.request(9, shell("true")).unwrap();
	let id = broker.pending()[0].id;
	drop(wait);
	assert!(broker.pending().is_empty());
	assert!(matches!(
		receiver.try_recv(),
		Ok(ApprovalEvent::Requested(_))
	));
	assert!(matches!(
		receiver.try_recv(),
		Ok(ApprovalEvent::Resolved { request_id, session_id: 9 }) if request_id == id
	));
}

#[tokio::test]
async fn disabling_listener_denies_pending_requests() {
	let broker = Broker::new();
	let _receiver = broker.subscribe();
	broker.set_listener(true);
	let wait = broker.request(10, shell("true")).unwrap();
	broker.set_listener(false);
	let resolution = wait.wait().await.unwrap();
	assert_eq!(resolution.decision, ApprovalDecision::Denied);
	assert!(resolution.reason.unwrap().contains("listener closed"));
}

#[tokio::test]
async fn an_answer_settles_the_identical_call_waiting_behind_it() {
	let broker = Broker::new();
	let _receiver = broker.subscribe();
	broker.set_listener(true);
	let asked = broker.request(1, tool("write_file", "path a.rs")).unwrap();
	let twin = broker.request(2, tool("write_file", "path a.rs")).unwrap();
	assert_eq!(broker.pending().len(), 2);

	let id = broker.pending()[0].id;
	assert_eq!(
		broker
			.inner
			.resolve(1, id, ApprovalDecision::ApprovedAlways, None)
			.unwrap()
			.subject,
		tool("write_file", "path a.rs")
	);
	assert_eq!(
		asked.wait().await.unwrap().decision,
		ApprovalDecision::ApprovedAlways
	);

	// The identical call queued behind it on the other tab runs without asking again.
	assert_eq!(broker.inner.approve_tool("write_file", "path a.rs"), 1);
	assert_eq!(
		twin.wait().await.unwrap().decision,
		ApprovalDecision::Approved
	);
	assert!(broker.pending().is_empty());
}

#[tokio::test]
async fn an_answer_leaves_a_different_call_of_the_same_tool_waiting() {
	let broker = Broker::new();
	let _receiver = broker.subscribe();
	broker.set_listener(true);
	let asked = broker.request(1, tool("write_file", "path a.rs")).unwrap();
	let other_file = broker.request(2, tool("write_file", "path b.rs")).unwrap();
	assert_eq!(broker.pending().len(), 2);

	let id = broker.pending()[0].id;
	broker
		.inner
		.resolve(1, id, ApprovalDecision::ApprovedAlways, None)
		.unwrap();
	asked.wait().await.unwrap();

	// A write to another file was never shown in that shape: it keeps its own ask.
	assert_eq!(broker.inner.approve_tool("write_file", "path a.rs"), 0);
	assert_eq!(broker.pending().len(), 1);
	assert_eq!(broker.pending()[0].subject, tool("write_file", "path b.rs"));
	drop(other_file);
}

#[tokio::test]
async fn an_answer_never_touches_a_call_of_another_tool() {
	let broker = Broker::new();
	let _receiver = broker.subscribe();
	broker.set_listener(true);
	let write = broker.request(1, tool("write_file", "path a.rs")).unwrap();
	let grep = broker.request(2, tool("grep", "path a.rs")).unwrap();
	let command = broker.request(2, shell("true")).unwrap();
	assert_eq!(broker.pending().len(), 3);

	// The same summary on another tool is not the same call, and a shell command is
	// arbitrary, so no answer of this kind reaches it at all.
	assert_eq!(broker.inner.approve_tool("write_file", "path a.rs"), 1);
	assert_eq!(
		write.wait().await.unwrap().decision,
		ApprovalDecision::Approved
	);
	assert_eq!(broker.pending().len(), 2);
	assert_eq!(broker.pending()[0].subject, tool("grep", "path a.rs"));
	assert_eq!(broker.pending()[1].subject, shell("true"));
	drop(grep);
	drop(command);
}

#[test]
fn only_a_tool_remembers_an_answer() {
	assert!(!request(0, 1, shell("ls")).remembers());
	assert_eq!(request(0, 1, shell("ls")).tool_name(), "shell");
	let grep = request(0, 1, tool("grep", "pattern todo"));
	assert!(grep.remembers());
	assert_eq!(grep.tool_name(), "grep");
}
