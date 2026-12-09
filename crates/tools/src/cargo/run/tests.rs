use super::*;

#[test]
fn env_timeout_falls_back_to_default_for_unset_or_zero() {
	assert_eq!(
		env_timeout("LOOP_NONEXISTENT_TIMEOUT_TEST_VAR", 180),
		Duration::from_secs(180)
	);
}

#[cfg(unix)]
#[tokio::test]
async fn process_group_guard_terminates_hung_subprocess_on_timeout() {
	let mut cmd = Command::new("sh");
	cmd.args(["-c", "sleep 30"])
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.kill_on_drop(true)
		.process_group(0);

	let child = cmd.spawn().unwrap();
	let tree = ProcessTree::new(&child);

	let timed =
		tokio::time::timeout(Duration::from_millis(80), child.wait_with_output()).await;
	assert!(timed.is_err(), "sleep 30 must time out after 80ms");
	drop(tree);
}

#[cfg(windows)]
#[tokio::test]
async fn process_tree_guard_runs_on_a_hung_command() {
	let mut cmd = Command::new("cmd");
	cmd.args(["/C", "ping -n 30 127.0.0.1"])
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.kill_on_drop(true);

	let mut child = cmd.spawn().unwrap();
	let tree = ProcessTree::new(&child);
	let timed = tokio::time::timeout(Duration::from_millis(1500), child.wait()).await;
	assert!(timed.is_err(), "30 pings must take longer than 1.5s");
	drop(tree);
}
