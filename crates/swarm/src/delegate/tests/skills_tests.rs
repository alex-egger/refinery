use super::*;

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn a_task_names_skills_and_an_unknown_one_fails_before_anything_is_taken() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap();
	let unknown = prepare_subagent_launch(
		SubagentSpec {
			prompt: "read only".to_string(),
			skills: vec!["no-such-skill".to_string()],
			..Default::default()
		},
		false,
	);
	let error = match unknown {
		Err(error) => error.to_string(),
		Ok(_) => panic!("an unknown skill cannot launch a worker"),
	};
	let mut installed: Vec<&str> = refinery_skills::BUILTINS
		.iter()
		.map(|(name, _)| *name)
		.collect();
	installed.sort_unstable();
	assert!(
		error.starts_with(&format!(
			"unknown skill `no-such-skill`; installed: {}",
			installed.join(", ")
		)),
		"{error}"
	);

	let budget = Arc::new(SharedBudget::default());
	let scope = SessionScope::interactive(78, Arc::clone(&budget));
	let prepared = with_session_scope(scope, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "read only".to_string(),
				role: Some("analyst".to_string()),
				// Trimmed, deduplicated, and blanks dropped.
				skills: vec![
					" data-analysis ".to_string(),
					"data-analysis".to_string(),
					String::new(),
				],
				..Default::default()
			},
			false,
		)
	})
	.await
	.expect("a task with an installed skill prepares");
	assert_eq!(prepared.skills, ["data-analysis"]);
	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::Relaxed);
	finish_subagent(
		prepared.task_id,
		WorkerOutcome::Completed("test cleanup".into()),
		0,
		false,
	);
}

#[test]
fn a_role_without_the_tools_the_method_names_is_refused() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap();
	let refused = prepare_subagent_launch(
		SubagentSpec {
			prompt: "read only".to_string(),
			role: Some("research".to_string()),
			skills: vec!["data-analysis".to_string()],
			..Default::default()
		},
		false,
	);
	let Err(error) = refused else {
		panic!("a research worker cannot run the data method");
	};
	assert_eq!(
		error.to_string(),
		"skill `data-analysis` names tools the `research` role is not given: csv_profile, \
			 xlsx_read. Its method belongs to the `analyst` role."
	);
}
