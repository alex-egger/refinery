use super::*;

#[test]
fn child_model_resolution_preserves_configured_role_defaults_and_overrides() {
	let config = SwarmConfig {
		worker_model: ModelSpec::Custom("acme/worker".to_string()),
		lead_model: ModelSpec::Hy4,
		..SwarmConfig::default()
	};
	for role in [SwarmRole::Research, SwarmRole::Polecat] {
		for omitted in [None, Some(""), Some("   ")] {
			assert_eq!(
				resolve_subagent_model(omitted, role, &config).unwrap(),
				config.worker_model
			);
		}
	}
	for role in [SwarmRole::ConvoyLead, SwarmRole::RigLead] {
		assert_eq!(
			resolve_subagent_model(None, role, &config).unwrap(),
			ModelSpec::Hy4
		);
	}
	assert_eq!(
		resolve_subagent_model(Some(" kimi "), SwarmRole::Research, &config).unwrap(),
		ModelSpec::Kimi
	);
}

#[test]
fn a_task_model_beats_the_role_table_and_the_table_beats_the_tier_default() {
	let mut config = SwarmConfig {
		worker_model: ModelSpec::Custom("acme/worker".to_string()),
		lead_model: ModelSpec::Hy4,
		..SwarmConfig::default()
	};
	config
		.role_models
		.insert("research".to_string(), ModelSpec::Kimi);
	// The table answers before the tier default: this Scout runs where the table sends it.
	assert_eq!(
		resolve_subagent_model(None, SwarmRole::Research, &config).unwrap(),
		ModelSpec::Kimi
	);
	// A role the table does not name keeps the tier default it would have had.
	assert_eq!(
		resolve_subagent_model(None, SwarmRole::Polecat, &config).unwrap(),
		config.worker_model
	);
	// A task that names a model of its own is answered by it, whatever the table says.
	assert_eq!(
		resolve_subagent_model(Some("glm"), SwarmRole::Research, &config).unwrap(),
		ModelSpec::Glm
	);
}

#[test]
fn child_usage_caps_prefer_task_overrides_then_subagent_defaults() {
	let config = BudgetConfig {
		subagent_max_tokens: Some(100_000),
		subagent_max_cost_usd: Some(0.5),
		..BudgetConfig::default()
	};
	let defaults =
		resolve_subagent_usage_limits(250, None, None, SwarmRole::Research, &config);
	assert_eq!(defaults.max_turns, 250);
	assert_eq!(defaults.max_tokens, Some(100_000));
	assert_eq!(defaults.max_cost_usd, Some(0.5));

	let overrides = resolve_subagent_usage_limits(
		250,
		Some(250_000),
		Some(1.25),
		SwarmRole::Research,
		&config,
	);
	assert_eq!(overrides.max_tokens, Some(250_000));
	assert_eq!(overrides.max_cost_usd, Some(1.25));

	let invalid_overrides =
		resolve_subagent_usage_limits(250, Some(0), Some(-1.0), SwarmRole::Research, &config);
	assert_eq!(invalid_overrides.max_tokens, Some(100_000));
	assert_eq!(invalid_overrides.max_cost_usd, Some(0.5));

	let unlimited = resolve_subagent_usage_limits(
		40,
		None,
		None,
		SwarmRole::Research,
		&BudgetConfig::default(),
	);
	assert_eq!(unlimited.max_tokens, Some(250_000));
	assert_eq!(unlimited.max_cost_usd, None);
}

#[test]
fn prepare_subagent_supports_hundreds_of_turns_and_budget_caps() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	let prepared = prepare_subagent_launch(
		SubagentSpec {
			prompt: "deep codebase audit".to_string(),
			role: Some("research".to_string()),
			model: Some("glm".to_string()),
			max_turns: Some(250),
			max_tokens: Some(400_000),
			max_cost_usd: Some(1.25),
			worktree: None,
			owns: None,
			reads: None,
			convoy_assignment: None,
			autonomy: None,
			tool_policy: None,
			required_tools: Vec::new(),
			..Default::default()
		},
		false,
	)
	.unwrap();
	assert_eq!(prepared.limits.max_turns, 250);
	assert_eq!(prepared.limits.max_tokens, Some(400_000));
	assert_eq!(prepared.limits.max_cost_usd, Some(1.25));
	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
	// The runner owns the terminal transition for this fixture, as in production.
	finish_subagent(prepared.task_id, WorkerOutcome::Cancelled, 0, false);
}

#[test]
fn worktree_routing_uses_role_predicate() {
	assert!(use_auto_worktree(SwarmRole::Polecat, None, true));
	assert!(!use_auto_worktree(SwarmRole::Polecat, None, false));
	assert!(use_auto_worktree(SwarmRole::Polecat, Some(true), false));
	assert!(!use_auto_worktree(SwarmRole::Polecat, Some(false), true));
	for role in [
		SwarmRole::Research,
		SwarmRole::ConvoyLead,
		SwarmRole::RigLead,
	] {
		assert!(
			!use_auto_worktree(role, None, true),
			"{role:?} must not get a worktree"
		);
		assert!(
			!use_auto_worktree(role, Some(true), true),
			"{role:?} must not get a worktree"
		);
	}
}

#[test]
fn prepare_subagent_rejects_unknown_role() {
	let err = prepare_subagent_launch(
		SubagentSpec {
			prompt: "inspect symbols".to_string(),
			role: Some("enginer".to_string()),
			..SubagentSpec::default()
		},
		false,
	)
	.err()
	.expect("typo must not fall back to research");
	assert!(err.to_string().contains("unknown subagent role"));
}

/// The tool boundary must reproduce the registry gate even if a caller invokes it directly.
#[tokio::test]
async fn max_depth_direct_delegate_call_fails_before_spawning() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let spawns_before = test_spawn_calls();
	let queued_before = queued_subagent_count();

	// The depth gate rejects synchronously before any spawn or yield, so the counter lock
	// can stay held across the entire tool call without an await point.
	let err = with_task_workspace(SwarmTaskContext::new_root(3, 3), async {
		DelegateTask
			.call(
				&mut ToolContext::new(),
				DelegateTaskArgs {
					task: Some("spawn a worker at the depth ceiling".into()),
					role: Some("polecat".into()),
					..DelegateTaskArgs::default()
				},
			)
			.await
	})
	.now_or_never()
	.expect("depth gate must reject without yielding")
	.expect_err("direct delegation at max depth must be rejected");

	assert!(
		err.to_string().contains("cannot delegate at depth 3/3"),
		"unexpected error: {err}"
	);
	assert_eq!(
		test_spawn_calls(),
		spawns_before,
		"no worker may be spawned"
	);
	assert_eq!(
		queued_subagent_count(),
		queued_before,
		"no worker may be queued"
	);
}

#[tokio::test]
async fn below_depth_and_root_delegate_calls_pass_the_orchestration_gate() {
	// Empty args reach argument validation (or env loading) but never the depth gate.
	for ctx in [None, Some(SwarmTaskContext::new_root(2, 3))] {
		let err = match ctx {
			Some(ctx) => {
				with_task_workspace(ctx, async {
					DelegateTask
						.call(&mut ToolContext::new(), DelegateTaskArgs::default())
						.await
						.err()
				})
				.await
			}
			None => DelegateTask
				.call(&mut ToolContext::new(), DelegateTaskArgs::default())
				.await
				.err(),
		};
		assert!(
			!err.as_ref()
				.is_some_and(|e| e.to_string().contains("cannot delegate at depth")),
			"allowed caller was rejected by the depth gate: {err:?}"
		);
	}
}

#[test]
fn host_write_lease_held_for_worktree_false_and_released_on_discard_finish_and_drop() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let host_ws = &*refinery_tools::workspace::WORKSPACE_ROOT;
	assert!(!crate::worktree::is_host_write_lease_held(host_ws));

	// Prepare explicit worktree=false mutating worker (does NOT require a clean host checkout!).
	let first = prepare_subagent(
		SubagentSpec {
			prompt: "exclusive host task 1".into(),
			role: Some("engineer".into()),
			worktree: Some(false),
			owns: Some(vec!["src/tools/workspace.rs".into()]),
			..SubagentSpec::default()
		},
		false,
	)
	.expect("acquire host write lease");
	let first_id = first.task_id;
	assert!(crate::worktree::is_host_write_lease_held(host_ws));
	let first_rec = get_subagent_record(first_id).expect("record");
	assert!(
		first_rec
			.base_revision
			.as_deref()
			.is_some_and(|s| !s.is_empty()),
		"host base_revision should be captured from HEAD"
	);

	// Disjoint owns STILL blocked on host checkout because exclusive host write lease is held!
	let conflict = match prepare_subagent(
		SubagentSpec {
			prompt: "exclusive host task 2".into(),
			role: Some("engineer".into()),
			worktree: Some(false),
			owns: Some(vec!["src/tools/refactor.rs".into()]),
			..SubagentSpec::default()
		},
		false,
	) {
		Ok(unexpected) => {
			discard_unspawned_subagent(unexpected, "cleanup");
			panic!("expected host write lease conflict");
		}
		Err(e) => e,
	};
	assert!(conflict.to_string().contains("host write lease conflict"));

	// Path A: discard_unspawned_subagent releases the lease immediately.
	discard_unspawned_subagent(first, "discarded");
	assert!(!crate::worktree::is_host_write_lease_held(host_ws));
	drop_record(first_id);

	// Path B: terminal finish_subagent releases the lease, and dropping unspawned guard also releases.
	let second = prepare_subagent(
		SubagentSpec {
			prompt: "exclusive host task 3".into(),
			role: Some("engineer".into()),
			worktree: Some(false),
			..SubagentSpec::default()
		},
		false,
	)
	.expect("reacquire after discard");
	let second_id = second.task_id;
	assert!(crate::worktree::is_host_write_lease_held(host_ws));
	finish_subagent(
		second_id,
		WorkerOutcome::Completed("done".into()),
		25,
		false,
	);
	assert!(!crate::worktree::is_host_write_lease_held(host_ws));
	drop(second);
	drop_record(second_id);

	// Path C: raw drop of PreparedSubagentLaunch without discard/finish still releases lease.
	let third = prepare_subagent(
		SubagentSpec {
			prompt: "dropped launch".into(),
			role: Some("engineer".into()),
			worktree: Some(false),
			..SubagentSpec::default()
		},
		false,
	)
	.expect("reacquire after finish");
	let third_id = third.task_id;
	assert!(crate::worktree::is_host_write_lease_held(host_ws));
	drop(third);
	assert!(!crate::worktree::is_host_write_lease_held(host_ws));
	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::Relaxed);
	drop_record(third_id);
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn parent_autonomy_blocks_and_cannot_be_amplified_through_generic_delegate() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	let forbidden =
		SwarmTaskContext::new_root(1, 4).with_autonomy(envelope(3, false, Some(6)));
	let err = with_task_workspace(forbidden, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "forbidden delegate".into(),
				role: Some("polecat".into()),
				worktree: Some(false),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.err()
	.expect("parent with may_delegate=false must reject any launch");
	assert!(
		err.to_string()
			.contains("parent autonomy forbids delegation"),
		"{err}"
	);

	let parent = SwarmTaskContext::new_root(1, 2).with_autonomy(envelope(2, true, Some(6)));
	let err = with_task_workspace(parent, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "amplified depth".into(),
				role: Some("research".into()),
				autonomy: Some(envelope(4, true, Some(6))),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.err()
	.expect("child cannot widen persisted depth");
	assert!(
		err.to_string().contains("exceeds parent max_depth"),
		"{err}"
	);

	let parent = SwarmTaskContext::new_root(1, 4).with_autonomy(envelope(4, true, Some(6)));
	let err = with_task_workspace(parent, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "amplified turns".into(),
				role: Some("research".into()),
				max_turns: Some(7),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.err()
	.expect("explicit turns above the parent cap must fail");
	assert!(err.to_string().contains("exceeds autonomy cap 6"), "{err}");
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn launch_envelope_freezes_turn_cap_and_depth_across_nested_launches() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	// The parent envelope is narrower than the live config: descendants keep the frozen policy.
	let parent = SwarmTaskContext::new_root(1, 3).with_autonomy(envelope(3, true, Some(7)));
	let child = with_task_workspace(parent, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "nested lead".into(),
				role: Some("convoy_lead".into()),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.expect("child launch");
	assert_eq!(child.limits.max_turns, 7);
	assert_eq!(child.max_depth, 3);
	assert_eq!(child.autonomy, envelope(3, true, Some(7)));
	let child_ctx =
		SwarmTaskContext::new_root(child.depth, child.max_depth).with_autonomy(child.autonomy);
	let child_id = child.task_id;
	drop(child);

	let grandchild = with_task_workspace(child_ctx.clone(), async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "nested scout".into(),
				role: Some("research".into()),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.expect("grandchild inherits the frozen envelope");
	assert_eq!(grandchild.limits.max_turns, 7);
	assert_eq!(grandchild.autonomy.max_turns, Some(7));
	assert_eq!(grandchild.max_depth, 3);
	let grandchild_id = grandchild.task_id;
	drop(grandchild);

	let err = with_task_workspace(child_ctx.clone(), async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "widen turns".into(),
				role: Some("research".into()),
				max_turns: Some(8),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.err()
	.expect("turn cap cannot be widened");
	assert!(err.to_string().contains("exceeds autonomy cap 7"), "{err}");

	let err = with_task_workspace(child_ctx, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "widen depth".into(),
				role: Some("research".into()),
				autonomy: Some(envelope(8, true, Some(7))),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.err()
	.expect("config-level depth cannot widen a frozen envelope");
	assert!(
		err.to_string().contains("exceeds parent max_depth"),
		"{err}"
	);

	QUEUED_SUBAGENTS.fetch_sub(2, Ordering::SeqCst);
	finish_subagent(grandchild_id, WorkerOutcome::Cancelled, 0, false);
	finish_subagent(child_id, WorkerOutcome::Cancelled, 0, false);
	drop_record(grandchild_id);
	drop_record(child_id);
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn leaf_and_depth_ceiling_roles_cannot_gain_delegation() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

	let leaf = prepare_subagent_launch(
		SubagentSpec {
			prompt: "leaf scout".into(),
			role: Some("research".into()),
			autonomy: Some(envelope(4, true, Some(3))),
			..SubagentSpec::default()
		},
		false,
	)
	.expect("narrowing request is valid");
	assert!(!leaf.autonomy.may_delegate, "leaf role gained delegation");
	assert!(
		leaf.scope.read_only,
		"leaf role must enforce read-only scope"
	);
	assert_eq!(leaf.autonomy.max_turns, Some(3));
	assert_eq!(leaf.limits.max_turns, 3);
	let leaf_id = leaf.task_id;
	drop(leaf);

	let ceiling = SwarmTaskContext::new_root(4, 4).with_autonomy(envelope(4, true, None));
	let err = with_task_workspace(ceiling, async {
		prepare_subagent_launch(
			SubagentSpec {
				prompt: "lead beyond ceiling".into(),
				role: Some("convoy_lead".into()),
				..SubagentSpec::default()
			},
			false,
		)
	})
	.await
	.err()
	.expect("a lead at the depth ceiling cannot delegate further");
	assert!(err.to_string().contains("depth"), "{err}");

	QUEUED_SUBAGENTS.fetch_sub(1, Ordering::SeqCst);
	finish_subagent(leaf_id, WorkerOutcome::Cancelled, 0, false);
	drop_record(leaf_id);
}
