use super::*;
use crate::{
	approval::{
		ApprovalEvent, pending_approvals, resolve_approval, set_approval_listener,
		subscribe_approvals,
	},
	workspace::with_optional_interactive_session,
};

#[tokio::test]
async fn headless_shell_fails_before_spawning() {
	let error = shell_exec(ShellArgs {
		command: "printf never".into(),
		cwd: None,
		timeout_secs: None,
	})
	.await
	.unwrap_err();
	assert!(error.to_string().contains("interactive HITL"));
}

#[tokio::test]
async fn approved_command_executes_once() {
	let session_id = 48_101;
	let mut events = subscribe_approvals();
	set_approval_listener(true);
	let task = tokio::spawn(with_optional_interactive_session(
		Some(session_id),
		shell_exec(ShellArgs {
			command: "printf hitl-ok".into(),
			cwd: None,
			timeout_secs: Some(5),
		}),
	));
	let request = loop {
		match events.recv().await.unwrap() {
			ApprovalEvent::Requested(request) if request.session_id == session_id => {
				break request;
			}
			_ => continue,
		}
	};
	resolve_approval(session_id, request.id, ApprovalDecision::Approved).unwrap();
	let output = task.await.unwrap().unwrap();
	assert!(output.contains("hitl-ok"), "{output}");
	assert!(output.contains("exit status: 0"), "{output}");
}

#[tokio::test]
async fn a_pending_approval_is_listed_and_a_dropped_turn_refuses_it_by_itself() {
	let session_id = 48_102;
	let mut events = subscribe_approvals();
	set_approval_listener(true);
	let task = tokio::spawn(with_optional_interactive_session(
		Some(session_id),
		shell_exec(ShellArgs {
			command: "printf never".into(),
			cwd: None,
			timeout_secs: Some(5),
		}),
	));
	let request_id = loop {
		match events.recv().await.unwrap() {
			ApprovalEvent::Requested(request) if request.session_id == session_id => {
				break request.id;
			}
			_ => continue,
		}
	};
	assert!(
		pending_approvals()
			.iter()
			.any(|request| request.session_id == session_id && request.id == request_id)
	);
	// The turn is dropped while it waits: its own wait is the refusal, the request leaves
	// the list, and nothing was run.
	task.abort();
	let _ = task.await;
	assert!(
		pending_approvals()
			.iter()
			.all(|request| request.id != request_id)
	);
}

#[test]
fn output_is_sanitised_without_cutting_utf8() {
	let (text, _) = sanitize("\u{1b}[31mred\u{1b}[0m\u{7}\n".as_bytes(), 100);
	assert_eq!(text, "red\n");
	let (text, truncated) = sanitize("ééé".as_bytes(), 3);
	assert_eq!(text, "é");
	assert!(truncated);
}
