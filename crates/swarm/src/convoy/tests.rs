use super::*;
use crate::contract::{AutonomyEnvelope, TaskContract};
use refinery_base::{MAX_SWARM_DEPTH_CEILING, SwarmRole};

fn role_spec(id: &str, role: Option<&str>) -> ConvoyTaskSpec {
	ConvoyTaskSpec {
		id: id.into(),
		title: id.into(),
		prompt: format!("task {id}"),
		role: role.map(str::to_string),
		touch_paths: vec![format!("src/{id}.rs")],
		..Default::default()
	}
}

#[test]
fn create_materializes_contract_and_defaults_and_rejects_invalid_autonomy() {
	let mut spec = role_spec("explicit", None);
	spec.title = "Explicit title".into();
	spec.acceptance_filter = Some("focus_test".into());
	spec.contract = Some(TaskContract {
		objective: "Ship the fix".into(),
		acceptance: vec!["cargo check green".into()],
		manual_landing: false,
	});
	spec.autonomy = Some(AutonomyEnvelope {
		max_depth: 2,
		may_delegate: false,
		max_turns: Some(7),
	});
	let convoy = create_convoy("Explicit contract", "goal", vec![spec])
		.expect("valid explicit envelope");
	let task = &convoy.tasks[0];
	assert_eq!(
		task.contract.as_ref().expect("contract").objective,
		"Ship the fix"
	);
	assert_eq!(task.autonomy.expect("autonomy").max_depth, 2);
	assert!(task.evidence.is_empty());

	let mut legacy = role_spec("legacy", None);
	legacy.title = "Legacy title".into();
	legacy.acceptance_filter = Some("legacy_test".into());
	let convoy = create_convoy("Legacy contract", "goal", vec![legacy]).expect("legacy spec");
	let task = &convoy.tasks[0];
	let contract = task.contract.as_ref().expect("default contract");
	assert_eq!(contract.objective, "Legacy title");
	assert_eq!(
		contract.acceptance,
		vec!["Pass `cargo_test(filter: \"legacy_test\")`.".to_string()]
	);
	assert_eq!(
		task.autonomy.expect("default autonomy").max_depth,
		MAX_SWARM_DEPTH_CEILING
	);

	let mut invalid = role_spec("invalid", None);
	invalid.autonomy = Some(AutonomyEnvelope {
		max_depth: MAX_SWARM_DEPTH_CEILING + 1,
		..AutonomyEnvelope::default()
	});
	let error = create_convoy("Invalid envelope", "goal", vec![invalid])
		.expect_err("explicit amplification is rejected");
	assert!(error.to_string().contains("max_depth"), "{error}");
}

#[test]
fn create_rejects_unknown_role_before_persisting_convoy() {
	let title = "strict-role-rejection";
	let error = create_convoy(
		title,
		"strict creation",
		vec![role_spec("typo", Some("enginer"))],
	)
	.expect_err("unknown role must be rejected");
	assert!(
		error.to_string().contains("unknown convoy task role"),
		"unexpected error: {error}"
	);
	assert!(
		error.to_string().contains("typo"),
		"error should name the task: {error}"
	);
	assert!(
		list_convoys().iter().all(|c| c.title != title),
		"rejected create must not persist a Convoy"
	);
}

#[test]
fn create_defaults_blank_roles_to_polecat() {
	let convoy = create_convoy(
		"Blank roles",
		"Convoy default",
		vec![role_spec("absent", None), role_spec("empty", Some("   "))],
	)
	.expect("blank roles are valid");
	assert_eq!(convoy.tasks.len(), 2);
	assert!(
		convoy.tasks.iter().all(|t| t.role == SwarmRole::Polecat),
		"omitted and blank roles must both canonicalize to polecat"
	);
}

#[test]
fn create_accepts_canonical_roles_and_all_aliases() {
	let cases = refinery_base::role_launch::ROLE_ALIASES.to_vec();
	let specs: Vec<ConvoyTaskSpec> = cases
		.iter()
		.copied()
		.enumerate()
		.map(|(i, (raw, _))| role_spec(&format!("task-{i}"), Some(raw)))
		.collect();
	let convoy = create_convoy("Role matrix", "Strict roles", specs).expect("known roles");
	for (task, (raw, expected)) in convoy.tasks.iter().zip(cases.iter()) {
		assert_eq!(task.role, *expected, "role `{raw}`");
	}
}

#[test]
fn dag_validation_rejects_cycles_and_missing_dependencies() {
	let cyclic = vec![
		ConvoyTaskSpec {
			id: "a".into(),
			title: "A".into(),
			prompt: "do A".into(),
			role: Some("polecat".into()),
			depends_on: vec!["b".into()],
			..Default::default()
		},
		ConvoyTaskSpec {
			id: "b".into(),
			title: "B".into(),
			prompt: "do B".into(),
			role: Some("polecat".into()),
			depends_on: vec!["a".into()],
			..Default::default()
		},
	];
	assert!(validate_convoy_specs(&cyclic).is_err());
}

/// No task may own the harness's own gate: the file and directory lists are read at their edges,
/// and each spelling a path has. A task that could rewrite them could weaken the check that
/// constrains it, and the scope a commit is judged on would be its own to widen.
#[test]
fn a_task_may_not_claim_the_harness_s_own_verification_apparatus() {
	let claims = |touch_paths: &[&str]| ConvoyTaskSpec {
		touch_paths: touch_paths.iter().map(|path| path.to_string()).collect(),
		..role_spec("t", Some("polecat"))
	};

	for path in [
		"justfile",
		" justfile ",
		"./justfile",
		".github/workflows/ci.yml",
		".github/workflows",
		".github\\workflows\\release.yml",
		"crates/toolpack/src/profiles.rs",
		"crates/tools/src/cargo/",
		"crates/tools/src/workspace/protected.rs",
	] {
		let said = validate_convoy_specs(&[claims(&[path])])
			.expect_err(path)
			.to_string();
		assert!(
			said.contains("part of the harness's own verification apparatus"),
			"{path}: {said}"
		);
		assert!(said.contains("convoy task `t` claims"), "{path}: {said}");
	}
	assert!(
		create_convoy("Claims the gate", "goal", vec![claims(&["justfile"])]).is_err(),
		"creation is where a task is refused"
	);

	for path in [
		"src/lib.rs",
		"crates/tools/src/workspace.rs",
		"crates/tools/src/workspace/resolve.rs",
		"crates/swarm/src/refinery_guards.rs.bak",
		"crates/toolpack/src/cargo.rs",
		".github/dependabot.yml",
		"justfile.d/run.sh",
	] {
		validate_convoy_specs(&[claims(&[path])]).expect(path);
	}
}

/// A task that may write must say what it owns. Every other scope rule rests on this one: a
/// worker with no paths is in scope for the whole workspace, and a commit of it is judged against
/// nothing. A blank path is no path.
#[test]
fn a_task_that_may_write_must_name_the_paths_it_owns() {
	let task = |role: &str, touch_paths: &[&str]| ConvoyTaskSpec {
		touch_paths: touch_paths.iter().map(|path| path.to_string()).collect(),
		..role_spec("writer", Some(role))
	};

	for blank in [&[][..], &[""][..], &[" ", "\t"][..]] {
		for writer in ["polecat", "engineer"] {
			let said = create_convoy("No scope", "goal", vec![task(writer, blank)])
				.expect_err("a writer with no path is refused")
				.to_string();
			assert!(
				said.contains(
					"has the mutation-capable role `polecat` and no `touch_paths`; name the paths it owns"
				),
				"{writer}: {said}"
			);
			assert!(said.contains("convoy task `writer`"), "{writer}: {said}");
		}
	}

	for role in ["research", "convoy_lead", "rig_lead", "analyst", "rust"] {
		create_convoy("Reads only", "goal", vec![task(role, &[])])
			.unwrap_or_else(|error| panic!("{role} edits no file and needs no path: {error}"));
	}
	let convoy = create_convoy(
		"A blank beside a path",
		"goal",
		vec![task("polecat", &["", "src/lib.rs"])],
	)
	.expect("one named path is a scope");
	assert_eq!(
		convoy.tasks[0].touch_paths,
		vec!["src/lib.rs"],
		"the blank is dropped on the way in, so a stored writer always names a path"
	);
}

#[test]
fn wave_scheduler_serializes_overlapping_touch_paths_and_unlocks_dependents() {
	let convoy = create_convoy(
		"Wave test",
		"Verify scheduler",
		vec![
			ConvoyTaskSpec {
				id: "scout".into(),
				title: "Scout".into(),
				prompt: "inspect".into(),
				role: Some("research".into()),
				..Default::default()
			},
			ConvoyTaskSpec {
				id: "p1".into(),
				title: "Polecat 1".into(),
				prompt: "edit foo".into(),
				role: Some("polecat".into()),
				depends_on: vec!["scout".into()],
				touch_paths: vec!["src/foo.rs".into()],
				..Default::default()
			},
			ConvoyTaskSpec {
				id: "p2_overlap".into(),
				title: "Polecat 2 overlapping".into(),
				prompt: "also edit src".into(),
				role: Some("polecat".into()),
				depends_on: vec!["scout".into()],
				touch_paths: vec!["src".into()],
				..Default::default()
			},
			ConvoyTaskSpec {
				id: "p3_disjoint".into(),
				title: "Polecat 3 disjoint".into(),
				prompt: "edit bar".into(),
				role: Some("polecat".into()),
				depends_on: vec!["scout".into()],
				touch_paths: vec!["tests/bar.rs".into()],
				..Default::default()
			},
		],
	)
	.expect("valid convoy");

	let wave1 = claim_ready_wave(&convoy.id).unwrap();
	assert_eq!(wave1.len(), 1);
	assert_eq!(wave1[0].1.id, "scout");

	update_convoy_task(&convoy.id, "scout", |t| {
		t.status = ConvoyTaskStatus::Completed;
		t.artifact_summary = Some("Found foo at L10".into());
	});

	// `p1` and `p3_disjoint` should launch in parallel, while `p2_overlap` waits because `src` overlaps `src/foo.rs`!
	let wave2 = claim_ready_wave(&convoy.id).unwrap();
	let ids: Vec<&str> = wave2.iter().map(|(_, t)| t.id.as_str()).collect();
	assert_eq!(ids, vec!["p1", "p3_disjoint"]);

	// Once `p1` finishes & merges, `p2_overlap` becomes eligible.
	update_convoy_task(&convoy.id, "p1", |t| {
		t.status = ConvoyTaskStatus::Completed;
	});
	let wave3 = claim_ready_wave(&convoy.id).unwrap();
	assert_eq!(wave3.len(), 1);
	assert_eq!(wave3[0].1.id, "p2_overlap");
}

#[test]
fn dependents_wait_for_a_merged_dependency_not_an_unmerged_branch() {
	let convoy = create_convoy(
		"Merge gate",
		"Dependents must not start from a base that lacks the upstream work",
		vec![
			role_spec("upstream", Some("polecat")),
			ConvoyTaskSpec {
				id: "downstream".into(),
				title: "Downstream".into(),
				prompt: "build on upstream".into(),
				role: Some("polecat".into()),
				depends_on: vec!["upstream".into()],
				touch_paths: vec!["src/downstream.rs".into()],
				..Default::default()
			},
		],
	)
	.expect("valid convoy");

	let wave = claim_ready_wave(&convoy.id).expect("claim");
	assert_eq!(wave.len(), 1);
	assert_eq!(wave[0].1.id, "upstream");

	update_convoy_task(&convoy.id, "upstream", |t| {
		t.status = ConvoyTaskStatus::ReadyForRefinery;
		t.branch = Some("loop/task-upstream".into());
		t.commit_sha = Some("cafebabe".into());
	});
	assert!(
		claim_ready_wave(&convoy.id).expect("claim").is_empty(),
		"a dependency that has not been merged must not unlock its dependents"
	);

	update_convoy_task(&convoy.id, "upstream", |t| {
		t.status = ConvoyTaskStatus::Completed;
	});
	let wave = claim_ready_wave(&convoy.id).expect("claim");
	assert_eq!(wave.len(), 1);
	assert_eq!(wave[0].1.id, "downstream");
}

#[test]
fn attempt_is_serde_defaulted_and_bumped_on_claim() {
	let old_assignment: ConvoyAssignment = serde_json::from_value(serde_json::json!({
		"convoy_id": "convoy-legacy",
		"task_id": "legacy"
	}))
	.expect("legacy assignment without attempt");
	assert_eq!(old_assignment.attempt, 0);

	let convoy = create_convoy(
		"Attempt test",
		"Generation default",
		vec![ConvoyTaskSpec {
			id: "legacy".into(),
			title: "Legacy".into(),
			prompt: "do work".into(),
			touch_paths: vec!["src/legacy.rs".into()],
			..Default::default()
		}],
	)
	.expect("valid convoy");
	let mut value = serde_json::to_value(&convoy).expect("serializable convoy");
	value["tasks"][0]
		.as_object_mut()
		.expect("task object")
		.remove("attempt");
	let restored: Convoy = serde_json::from_value(value).expect("legacy convoy");
	assert_eq!(restored.tasks[0].attempt, 0);

	let wave = claim_ready_wave(&convoy.id).expect("claim");
	assert_eq!(wave[0].1.attempt, 1);
	assert_eq!(wave[0].1.status, ConvoyTaskStatus::Running);
}
#[test]
fn create_convoy_preserves_task_tool_policy() {
	use crate::tool_exposure::TaskToolPolicy;

	let policy = TaskToolPolicy {
		native_tools: Some(vec!["read_file".into(), "grep".into()]),
		mcp_tools: Some(vec!["time".into()]),
	};
	let convoy = create_convoy(
		"Policy test",
		"Preserve tool policy in DAG",
		vec![ConvoyTaskSpec {
			id: "policy-task".into(),
			title: "Narrowed Task".into(),
			prompt: "do work".into(),
			role: Some("polecat".into()),
			touch_paths: vec!["src/policy_task.rs".into()],
			tool_policy: Some(policy.clone()),
			..Default::default()
		}],
	)
	.expect("valid convoy");

	assert_eq!(convoy.tasks[0].tool_policy, Some(policy.sanitized()));

	let json = serde_json::to_string(&convoy).expect("serialize convoy");
	let roundtrip: Convoy = serde_json::from_str(&json).expect("deserialize convoy");
	assert_eq!(roundtrip.tasks[0].tool_policy, convoy.tasks[0].tool_policy);
}
