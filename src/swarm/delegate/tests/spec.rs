use super::*;

#[test]
fn subagent_spec_defaults_and_deserializes() {
	let json = r#"{"task": "inspect symbols", "role": "research", "max_turns": 8}"#;
	let parsed: DelegateTaskArgs = serde_json::from_str(json).unwrap();
	assert_eq!(parsed.task.as_deref(), Some("inspect symbols"));
	assert_eq!(parsed.role.as_deref(), Some("research"));
	assert_eq!(parsed.max_turns, Some(8));
}

#[test]
fn batch_tasks_deserialize_correctly() {
	let json = r#"{
		"tasks": [
			{"prompt": "task 1", "role": "research"},
			{"prompt": "task 2", "role": "engineer", "max_turns": 10}
		],
		"background": true
	}"#;
	let parsed: DelegateTaskArgs = serde_json::from_str(json).unwrap();
	assert!(parsed.tasks.is_some());
	assert_eq!(parsed.background, Some(true));
	let list = parsed.tasks.unwrap();
	assert_eq!(list.len(), 2);
	assert_eq!(list[0].role.as_deref(), Some("research"));
	assert_eq!(list[1].role.as_deref(), Some("engineer"));
	assert_eq!(list[1].max_turns, Some(10));
}

#[test]
fn subagent_args_deserialize_lifecycle_actions() {
	let raw = serde_json::json!({
		"action": "steer",
		"task_id": 42,
		"directive": "focus on cargo.rs"
	});
	let args: DelegateTaskArgs = serde_json::from_value(raw).unwrap();
	assert_eq!(args.action.as_deref(), Some("steer"));
	assert_eq!(args.task_id, Some(42));
	assert_eq!(args.directive.as_deref(), Some("focus on cargo.rs"));
}

#[test]
fn prepare_subagent_rejects_overlapping_explicit_owns_and_batch_conflicts() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	// Intra-batch overlap rejected before any worktree creation.
	let err = super::super::spec::prevalidate_batch_specs(&[
		SubagentSpec {
			prompt: "worker 1".into(),
			role: Some("engineer".into()),
			owns: Some(vec!["src/tools".into()]),
			worktree: Some(true),
			..SubagentSpec::default()
		},
		SubagentSpec {
			prompt: "worker 2".into(),
			role: Some("engineer".into()),
			owns: Some(vec!["src/tools/workspace.rs".into()]),
			worktree: Some(true),
			..SubagentSpec::default()
		},
	])
	.expect_err("intra-batch overlap must fail");
	assert!(err.to_string().contains("scope conflict"));

	// Disjoint explicit owns pass prevalidation.
	super::super::spec::prevalidate_batch_specs(&[
		SubagentSpec {
			prompt: "worker 1".into(),
			role: Some("engineer".into()),
			owns: Some(vec!["src/tools/workspace.rs".into()]),
			worktree: Some(true),
			..SubagentSpec::default()
		},
		SubagentSpec {
			prompt: "worker 2".into(),
			role: Some("engineer".into()),
			owns: Some(vec!["src/tools/refactor.rs".into()]),
			worktree: Some(true),
			..SubagentSpec::default()
		},
	])
	.expect("disjoint owns should pass");

	// Active/queued mutating worker holds explicit `owns` reservation until discarded/finished.
	let active_launch = prepare_subagent(
		SubagentSpec {
			prompt: "active host worker".into(),
			role: Some("engineer".into()),
			worktree: Some(false),
			owns: Some(vec!["src/tools/delegate/**".into()]),
			..SubagentSpec::default()
		},
		false,
	)
	.expect("prepare active mutating worker");
	let active_id = active_launch.task_id;

	// Overlapping mutating worker (even requesting worktree=true) is rejected before launch!
	let overlap_err = match prepare_subagent(
		SubagentSpec {
			prompt: "conflicting worktree worker".into(),
			role: Some("engineer".into()),
			worktree: Some(true),
			owns: Some(vec!["src/tools/delegate/spec.rs".into()]),
			..SubagentSpec::default()
		},
		false,
	) {
		Ok(unexpected) => {
			discard_unspawned_subagent(unexpected, "cleanup");
			panic!("expected scope conflict error");
		}
		Err(e) => e,
	};
	assert!(overlap_err.to_string().contains("scope conflict"));

	// Read-only `research` worker reading the same directory does NOT conflict and needs no write lease.
	let reader_launch = prepare_subagent(
		SubagentSpec {
			prompt: "read-only scout".into(),
			role: Some("research".into()),
			reads: Some(vec!["src/tools/delegate".into()]),
			..SubagentSpec::default()
		},
		false,
	)
	.expect("research worker should not conflict with mutating worker");
	let reader_id = reader_launch.task_id;
	discard_unspawned_subagent(reader_launch, "test cleanup");
	discard_unspawned_subagent(active_launch, "test cleanup");
	drop_record(reader_id);
	drop_record(active_id);
}

#[tokio::test]
async fn nested_scope_containment_enforced_and_inherited_on_prepare() {
	let parent_scope = crate::swarm::worktree::TaskScope::try_new(
		["src/tools/delegate"],
		["src/tools/delegate", "src/swarm"],
	)
	.expect("parent scope");
	let parent_ctx =
		crate::tools::workspace::SwarmTaskContext::new_root(1, 4).with_scope(parent_scope);

	crate::tools::workspace::with_task_workspace(parent_ctx, async {
		let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
		// 1. Valid child research scout narrowed inside parent readable scope.
		let ok_reader = prepare_subagent(
			SubagentSpec {
				prompt: "inspect types".into(),
				role: Some("research".into()),
				reads: Some(vec!["src/swarm/types.rs".into()]),
				..SubagentSpec::default()
			},
			false,
		)
		.expect("contained child reader should succeed");
		let ok_reader_id = ok_reader.task_id;
		discard_unspawned_subagent(ok_reader, "cleanup");
		drop_record(ok_reader_id);

		// 2. Child reader attempting to escape parent reads fails.
		let bad_reader = prepare_subagent(
			SubagentSpec {
				prompt: "escape read".into(),
				role: Some("research".into()),
				reads: Some(vec!["src/main.rs".into()]),
				..SubagentSpec::default()
			},
			false,
		);
		assert!(bad_reader.is_err(), "child read escaping parent must fail");

		// 3. Child mutating worker attempting to write to parent read-only path fails.
		let bad_writer = prepare_subagent(
			SubagentSpec {
				prompt: "escape write".into(),
				role: Some("engineer".into()),
				worktree: Some(false),
				owns: Some(vec!["src/swarm/types.rs".into()]),
				..SubagentSpec::default()
			},
			false,
		);
		assert!(
			bad_writer.is_err(),
			"child write outside parent owns must fail"
		);

		// 4. Child mutating worker passing explicit empty `owns: []` to widen restricted parent fails.
		let widen_writer = prepare_subagent(
			SubagentSpec {
				prompt: "widen write".into(),
				role: Some("engineer".into()),
				worktree: Some(false),
				owns: Some(vec![]),
				..SubagentSpec::default()
			},
			false,
		);
		assert!(
			widen_writer.is_err(),
			"explicit empty owns must not widen restricted parent"
		);

		// 5. Child mutating worker omitting `owns`/`reads` inherits parent bounds cleanly.
		let inherited = prepare_subagent(
			SubagentSpec {
				prompt: "inherit parent scope".into(),
				role: Some("engineer".into()),
				worktree: Some(false),
				owns: None,
				reads: None,
				..SubagentSpec::default()
			},
			false,
		)
		.expect("omitted scopes inherit parent bounds");
		let inherited_id = inherited.task_id;
		let rec = get_subagent_record(inherited_id).expect("record exists");
		assert_eq!(rec.owns, vec!["src/tools/delegate".to_string()]);
		assert!(rec.reads.contains(&"src/swarm".to_string()));
		discard_unspawned_subagent(inherited, "cleanup");
		drop_record(inherited_id);
	})
	.await;
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn convoy_touch_paths_become_child_write_scope() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let parent_scope =
		crate::swarm::worktree::TaskScope::try_new(["src/swarm"], ["src/swarm"])
			.expect("parent scope");

	let child = with_task_workspace(
		SwarmTaskContext::new_root(1, 4).with_scope(parent_scope.clone()),
		async {
			prepare_subagent_launch(
				SubagentSpec {
					prompt: "convoy scoped writer".into(),
					role: Some("engineer".into()),
					worktree: Some(true),
					owns: Some(vec!["src/swarm/contract.rs".into()]),
					..SubagentSpec::default()
				},
				false,
			)
		},
	)
	.await
	.expect("touch path contained in parent scope");
	assert_eq!(child.scope.owns, vec!["src/swarm/contract.rs".to_string()]);
	let child_id = child.task_id;
	// An isolated worker gets a worktree under the crate, and a discard keeps it on purpose, so
	// this test takes its own down afterwards.
	let child_worktree = child.task_worktree.clone();

	let err = with_task_workspace(
		SwarmTaskContext::new_root(1, 4).with_scope(parent_scope),
		async {
			prepare_subagent_launch(
				SubagentSpec {
					prompt: "convoy escape".into(),
					role: Some("engineer".into()),
					worktree: Some(true),
					owns: Some(vec!["src/main.rs".into()]),
					..SubagentSpec::default()
				},
				false,
			)
		},
	)
	.await
	.err()
	.expect("touch path outside parent scope must be refused");
	assert!(err.to_string().contains("scope"), "{err}");

	discard_unspawned_subagent(
		crate::swarm::delegate::PreparedSubagentLaunch {
			task_id: child_id,
			spec: SubagentSpec::default(),
			prepared: child,
		},
		"test cleanup",
	);
	drop_record(child_id);
	if let Some(worktree) = child_worktree {
		crate::swarm::worktree::remove_task_worktree(
			&WORKSPACE_ROOT,
			&worktree.worktree_git_root,
			Some(&worktree.branch),
			true,
		)
		.expect("take the test's worktree down");
	}
}
