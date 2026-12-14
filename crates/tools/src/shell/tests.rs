use super::*;
use crate::{
	approval::{
		ApprovalEvent, pending_approvals, resolve_approval, set_approval_listener,
		subscribe_approvals,
	},
	unattended::{
		ShellGrant, UnattendedPolicy, clear_unattended_policy, install_unattended_policy,
	},
	workspace::{SwarmTaskContext, with_optional_interactive_session, with_task_workspace},
};

/// The approval broker and the unattended policy are both process-wide, so every test here runs
/// one at a time: a policy one test installed must not answer for another test's command.
static SHELL_TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Takes the installed policy away again, even when the test that installed it panics.
struct PolicyGuard;

impl Drop for PolicyGuard {
	fn drop(&mut self) {
		clear_unattended_policy();
	}
}

#[tokio::test]
async fn headless_shell_fails_before_spawning() {
	let _serial = SHELL_TESTS.lock().await;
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
	let _serial = SHELL_TESTS.lock().await;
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
	let output = task
		.await
		.unwrap()
		.unwrap_or_else(|error| panic!("the approved command did not run: {error}"));
	assert!(output.contains("hitl-ok"), "{output}");
	assert!(output.contains("exit status: 0"), "{output}");
}

#[tokio::test]
async fn a_pending_approval_is_listed_and_a_dropped_turn_refuses_it_by_itself() {
	let _serial = SHELL_TESTS.lock().await;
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

#[tokio::test]
async fn an_unattended_grant_runs_a_command_nobody_was_asked_about() {
	let _serial = SHELL_TESTS.lock().await;
	install_unattended_policy(UnattendedPolicy::new(vec![ShellGrant {
		role: None,
		commands: vec!["printf unattended-ok".to_string()],
	}]));
	let _policy = PolicyGuard;
	let output = shell_exec(ShellArgs {
		command: "printf unattended-ok".into(),
		cwd: None,
		timeout_secs: Some(5),
	})
	.await
	.unwrap_or_else(|error| panic!("an unattended grant did not run its command: {error}"));
	assert!(output.contains("unattended-ok"), "{output}");
	assert!(output.contains("exit status: 0"), "{output}");
	// Nobody was asked, so nothing is left waiting for an answer.
	assert!(pending_approvals().is_empty());
}

#[tokio::test]
async fn an_unattended_command_no_grant_names_is_refused_without_asking_anyone() {
	let _serial = SHELL_TESTS.lock().await;
	install_unattended_policy(UnattendedPolicy::new(vec![ShellGrant {
		role: None,
		commands: vec!["printf allowed".to_string()],
	}]));
	let _policy = PolicyGuard;
	let error = shell_exec(ShellArgs {
		command: "printf never".into(),
		cwd: None,
		timeout_secs: Some(5),
	})
	.await
	.unwrap_err();
	assert!(
		error.to_string().contains("no unattended shell grant"),
		"{error}"
	);
	assert!(pending_approvals().is_empty());
}

#[tokio::test]
async fn a_grant_named_for_a_role_reaches_only_that_role() {
	let _serial = SHELL_TESTS.lock().await;
	install_unattended_policy(UnattendedPolicy::new(vec![ShellGrant {
		role: Some("polecat".to_string()),
		commands: vec!["printf role-ok".to_string()],
	}]));
	let _policy = PolicyGuard;
	let granted = SwarmTaskContext::new_root(1, 4).with_role("polecat");
	let output = with_task_workspace(
		granted,
		shell_exec(ShellArgs {
			command: "printf role-ok".into(),
			cwd: None,
			timeout_secs: Some(5),
		}),
	)
	.await
	.unwrap_or_else(|error| panic!("a grant for the role did not run its command: {error}"));
	assert!(output.contains("role-ok"), "{output}");

	let other = SwarmTaskContext::new_root(1, 4).with_role("research");
	let error = with_task_workspace(
		other,
		shell_exec(ShellArgs {
			command: "printf role-ok".into(),
			cwd: None,
			timeout_secs: Some(5),
		}),
	)
	.await
	.unwrap_err();
	assert!(error.to_string().contains("research"), "{error}");
}

#[test]
fn output_is_sanitised_without_cutting_utf8() {
	let (text, _) = sanitize("\u{1b}[31mred\u{1b}[0m\u{7}\n".as_bytes(), 100);
	assert_eq!(text, "red\n");
	let (text, truncated) = sanitize("ééé".as_bytes(), 3);
	assert_eq!(text, "é");
	assert!(truncated);
}

/// A command the run holds a key for is not passed to the shell it runs in, read off a real
/// child's own environment. This machine is unix, and `/usr/bin/env` is where it keeps the
/// program that prints what it was given.
#[cfg(unix)]
#[test]
fn the_shell_s_child_does_not_inherit_this_run_s_keys() {
	if !std::path::Path::new("/bin/sh").exists()
		|| !std::path::Path::new("/usr/bin/env").exists()
	{
		return;
	}
	// The run's keys are one process-wide set and the test that changes it holds it for its
	// whole body, so the runtime is built here instead of the guard sitting across an await.
	// The tests of this file take turns on the one broker and policy, async or not.
	let _serial = SHELL_TESTS.blocking_lock();
	let run = |command: &str| {
		tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.build()
			.unwrap_or_else(|error| panic!("a runtime for one test: {error}"))
			.block_on(shell_exec(ShellArgs {
				command: command.to_string(),
				cwd: None,
				timeout_secs: Some(5),
			}))
	};
	// The test process cannot set environment variables of its own, so the run's key is given
	// a value the process already carries: `PATH`. Whatever the shell's child says, it must
	// not say that value, and an ordinary variable of the same environment must still be there.
	let carried = std::env::var("PATH").unwrap_or_default();
	assert!(!carried.is_empty(), "the test process has a PATH");
	let _turn = refinery_base::keys::TAKEN
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	refinery_base::keys::reset_for_tests();
	refinery_base::keys::set_for_tests(
		serde_json::from_str(&format!(
			r#"{{"brave":"{}"}}"#,
			carried.replace('\\', "\\\\").replace('"', "\\\"")
		))
		.unwrap_or_else(|error| panic!("the stand-in keys: {error}")),
	);

	install_unattended_policy(UnattendedPolicy::new(vec![ShellGrant {
		role: None,
		commands: vec!["/usr/bin/env".to_string()],
	}]));
	let _policy = PolicyGuard;
	let output = run("/usr/bin/env")
		.unwrap_or_else(|error| panic!("the stand-in command did not run: {error}"));
	assert!(
		!output.lines().any(|line| line.starts_with("PATH=")),
		"the key's value did not travel: {output}"
	);
	assert!(
		!output.contains(&carried),
		"the value the run holds is not in the child's environment"
	);
	assert!(
		["HOME=", "USER=", "LANG=", "TMPDIR="]
			.iter()
			.any(|ordinary| output.contains(ordinary)),
		"the child still inherits the environment but for the keys: {output}"
	);

	refinery_base::keys::reset_for_tests();
}
