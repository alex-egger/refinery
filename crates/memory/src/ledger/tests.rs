//! Tests for the ledger.

use std::sync::Arc;

use rig::agent::Scratchpad;
use rig::effect::EffectId;
use sqlx::SqlitePool;
use sqlx::sqlite::SqlitePoolOptions;

use super::*;
use crate::{TAKEN, install_for_tests, reset_for_tests};

fn app(pool: SqlitePool) -> Store {
	Store::on(pool, "/work/app")
}

/// What a provider reports for one call: 1,000 in, 200 out, a fifth of the input from the cache.
fn usage(cost: f64) -> TurnUsageSummary {
	TurnUsageSummary {
		input_tokens: Some(1_000),
		output_tokens: Some(200),
		reasoning_tokens: Some(50),
		total_tokens: Some(1_200),
		cached_tokens: Some(200),
		turn_cost: Some(cost),
	}
}

#[sqlx::test]
async fn a_tab_gets_one_row_and_a_second_tab_another(pool: SqlitePool) {
	let store = app(pool);
	let main = store.session(Some(1)).await.unwrap();
	assert_eq!(store.session(Some(1)).await.unwrap(), main, "made once");
	let other = store.session(Some(2)).await.unwrap();
	assert_ne!(main, other);
	assert_eq!(
		store.session(None).await.unwrap(),
		store.session(None).await.unwrap()
	);
	let rows = sqlx::query!(r#"SELECT tab, pid, workspace FROM sessions ORDER BY id"#)
		.fetch_all(&store.pool)
		.await
		.unwrap();
	assert_eq!(rows.len(), 3);
	assert_eq!((rows[0].tab, rows[0].workspace.as_str()), (1, "/work/app"));
	assert_eq!(rows[0].pid as u32, std::process::id());
	assert_eq!(rows[2].tab, 0, "a run with no tab is tab 0");
}

#[sqlx::test]
async fn model_calls_and_tool_calls_are_counted_per_agent(pool: SqlitePool) {
	let store = app(pool);
	let session = store.session(Some(1)).await.unwrap();
	store
		.model_request(
			session,
			"root",
			"z-ai/glm-5.3",
			&usage(0.0042),
			Duration::from_millis(1_530),
		)
		.await
		.unwrap();
	store
		.model_request(
			session,
			"analyst",
			"z-ai/glm-5.3",
			&usage(0.001),
			Duration::from_millis(900),
		)
		.await
		.unwrap();
	store
		.model_request(
			session,
			"root",
			"z-ai/glm-5.3",
			&TurnUsageSummary::default(),
			Duration::ZERO,
		)
		.await
		.unwrap();
	for (tool, outcome, asked) in [
		("read_file", Outcome::Ok, false),
		("write_file", Outcome::Ok, true),
		("shell", Outcome::Ok, true),
		("delete_file", Outcome::Denied, true),
		("delete_file", Outcome::Denied, false),
	] {
		store
			.tool_run(
				session,
				ToolCall {
					agent: "root",
					tool,
					class: "write",
					outcome,
					asked_user: asked,
					duration: Some(Duration::from_secs(2)),
					cost: None,
				},
			)
			.await
			.unwrap();
	}
	store
		.tool_run(
			session,
			ToolCall {
				agent: "analyst",
				tool: "csv_profile",
				class: "read",
				outcome: Outcome::Error,
				asked_user: false,
				duration: None,
				cost: None,
			},
		)
		.await
		.unwrap();

	let usage = store.usage(session).await.unwrap();
	assert_eq!(usage.spent.len(), 2, "one line per agent and model");
	let line = |agent: &str| usage.spent.iter().find(|line| line.agent == agent).unwrap();
	let (root, analyst) = (line("root"), line("analyst"));
	assert_eq!((root.agent.as_str(), root.calls), ("root", 2));
	// The second call reported nothing, so it added nothing but its count.
	assert_eq!(
		(root.input, root.output, root.reasoning, root.cached),
		(1_000, 200, 50, 200)
	);
	assert!(
		(root.cost - 0.0042).abs() < 1e-12,
		"a call with no cost adds nothing"
	);
	assert_eq!(root.unpriced, 1, "the call that named no price is counted");
	assert_eq!(
		(analyst.agent.as_str(), analyst.calls, analyst.input),
		("analyst", 1, 1_000)
	);
	assert_eq!(analyst.unpriced, 0, "a priced call is priced");

	assert_eq!(usage.ran.len(), 2);
	let line = |agent: &str| usage.ran.iter().find(|line| line.agent == agent).unwrap();
	let (root, analyst) = (line("root"), line("analyst"));
	assert_eq!((root.ok, root.error, root.denied, root.asked), (3, 0, 2, 3));
	assert_eq!(
		(analyst.ok, analyst.error, analyst.denied, analyst.asked),
		(0, 1, 0, 0)
	);

	assert_eq!(
		usage
			.refused
			.iter()
			.map(|r| (r.tool.as_str(), r.count))
			.collect::<Vec<_>>(),
		[("delete_file", 2)]
	);
	// Another tab's session sees none of it.
	let other = store.session(Some(2)).await.unwrap();
	assert!(store.usage(other).await.unwrap().spent.is_empty());
}

#[sqlx::test]
async fn the_whole_file_is_summed_and_an_empty_one_is_zero(pool: SqlitePool) {
	let store = app(pool);
	let first = store.lifetime().await.unwrap();
	assert_eq!((first.sessions, first.calls, first.cost), (0, 0, 0.0));
	assert!(store.by_model().await.unwrap().is_empty());

	let here = store.session(Some(1)).await.unwrap();
	let there = store.session(Some(7)).await.unwrap();
	store
		.model_request(here, "root", "z-ai/glm-5.3", &usage(0.01), Duration::ZERO)
		.await
		.unwrap();
	store
		.model_request(
			there,
			"osint",
			"tencent/hy4-flash",
			&usage(0.002),
			Duration::ZERO,
		)
		.await
		.unwrap();
	store
		.model_request(
			there,
			"osint",
			"tencent/hy4-flash",
			&usage(0.002),
			Duration::ZERO,
		)
		.await
		.unwrap();
	store
		.tool_run(
			here,
			ToolCall {
				agent: "root",
				tool: "shell",
				class: "run",
				outcome: Outcome::Denied,
				asked_user: true,
				duration: None,
				cost: None,
			},
		)
		.await
		.unwrap();

	let all = store.lifetime().await.unwrap();
	assert_eq!(
		(all.sessions, all.calls, all.input, all.output),
		(2, 3, 3_000, 600)
	);
	assert!((all.cost - 0.014).abs() < 1e-12);
	assert_eq!(all.unpriced, 0, "every call in this file was priced");
	assert_eq!((all.tools, all.denied), (1, 1));
	assert_eq!(
		store
			.by_model()
			.await
			.unwrap()
			.iter()
			.map(|m| (m.model.as_str(), m.calls))
			.collect::<Vec<_>>(),
		[("z-ai/glm-5.3", 1), ("tencent/hy4-flash", 2)],
		"the most costly first"
	);
}

#[test]
fn marks_follow_a_call_from_its_dispatch_to_its_outcome() {
	let pad = Scratchpad::default();
	let id = EffectId::from_raw(7);
	assert!(ToolMarks::waiting(&pad).is_empty());
	ToolMarks::permitted(&pad, id, "write_file", "write", true, false);
	ToolMarks::started(&pad, id, "write_file");
	let mark = ToolMarks::took(&pad, id).expect("a call that has an outcome");
	assert_eq!(
		(mark.tool.as_str(), mark.class, mark.asked, mark.denied),
		("write_file", "write", true, false)
	);
	assert!(mark.started.is_some());
	assert!(ToolMarks::took(&pad, id).is_none(), "taken once");

	// A refused call is still there when the turn moves on.
	let refused = EffectId::from_raw(8);
	ToolMarks::permitted(&pad, refused, "shell", "run", true, true);
	ToolMarks::started(&pad, EffectId::from_raw(9), "read_file");
	let waiting = ToolMarks::waiting(&pad);
	assert_eq!(waiting.len(), 1, "only a refused call is written");
	assert_eq!(
		(waiting[0].tool.as_str(), waiting[0].asked),
		("shell", true)
	);
	assert!(ToolMarks::waiting(&pad).is_empty(), "taken once");
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to the one installed file"
)]
async fn the_hook_writes_through_the_installed_file_and_never_opens_one() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();
	// With no file installed the hook has nothing to write to, and nothing happens.
	let hook = LedgerHook::new("root", &ModelSpec::default());
	hook.tool_call(
		ToolMark {
			tool: "read_file".to_string(),
			..Default::default()
		},
		Outcome::Ok,
		None,
	)
	.await;
	assert!(crate::take_notice().is_none());

	// One connection, so every call sees the same in-memory file.
	let pool = SqlitePoolOptions::new()
		.max_connections(1)
		.connect("sqlite::memory:")
		.await
		.unwrap();
	crate::MIGRATOR.run(&pool).await.unwrap();
	let store = Arc::new(Store::on(pool, "/work/app"));
	install_for_tests(Arc::clone(&store));
	hook.model_call(&usage(0.5), Some(Instant::now())).await;
	hook.tool_call(
		ToolMark {
			started: Some(Instant::now()),
			tool: "grep".to_string(),
			..Default::default()
		},
		Outcome::Ok,
		None,
	)
	.await;
	hook.tool_call(
		ToolMark {
			tool: "delete_file".to_string(),
			class: "write",
			asked: true,
			denied: true,
			..Default::default()
		},
		Outcome::Denied,
		None,
	)
	.await;
	let usage = store
		.usage(store.session(None).await.unwrap())
		.await
		.unwrap();
	assert_eq!(usage.spent[0].calls, 1);
	assert_eq!(
		(usage.ran[0].ok, usage.ran[0].denied, usage.ran[0].asked),
		(1, 1, 1)
	);
	// The session row was made for a run with no tab.
	assert_eq!(store.sessions.lock().await.len(), 1);
	reset_for_tests();
}

/// One attempt as a run would write it, with every field the reader checks named.
fn attempt_record<'a>(run_id: &'a str, outcome: &'a str, session: i64) -> Attempt<'a> {
	Attempt {
		run_id,
		session,
		agent: "root",
		kind: "root",
		model: "z-ai/glm-5.3",
		outcome,
		detail: "the model refused the tool call",
		source_fingerprint: "2a94ea8-dirty",
		started_at: "2026-12-04T18:03:11Z",
		ended_at: "2026-12-04T18:04:02Z",
	}
}

#[sqlx::test]
async fn an_attempt_is_written_once_and_read_back_newest_first(pool: SqlitePool) {
	let store = app(pool);
	let session = store.session(Some(1)).await.unwrap();
	store
		.attempt(attempt_record("run-1", "ok", session))
		.await
		.unwrap();
	store
		.attempt(attempt_record("run-2", "error", session))
		.await
		.unwrap();
	// A second hook riding the same run must not write it twice, and must not lose the file
	// over it either.
	store
		.attempt(attempt_record("run-1", "error", session))
		.await
		.unwrap();

	let attempts = store.recent_attempts(10).await.unwrap();
	assert_eq!(attempts.len(), 2, "the duplicate run was dropped");
	assert_eq!(attempts[0].outcome, "error", "newest first");
	assert_eq!(attempts[1].outcome, "ok", "and the first write stands");
	let first = &attempts[1];
	assert_eq!(first.agent, "root");
	assert_eq!(first.kind, "root");
	assert_eq!(first.model, "z-ai/glm-5.3");
	assert_eq!(first.detail, "the model refused the tool call");
	assert_eq!(first.source_fingerprint, "2a94ea8-dirty");
	assert_eq!(first.started_at, "2026-12-04T18:03:11Z");
	assert_eq!(first.ended_at, "2026-12-04T18:04:02Z");

	let newest = store.recent_attempts(1).await.unwrap();
	assert_eq!(newest.len(), 1, "a limit keeps the newest");
	assert_eq!(newest[0].outcome, "error");
}

#[test]
fn why_a_run_failed_is_one_bounded_line() {
	assert_eq!(
		detail_of("  \n  the model refused  \nmore"),
		"the model refused"
	);
	assert_eq!(detail_of("   \n\t"), "");
	let long = "x".repeat(DETAIL_MAX_CHARS + 20);
	assert_eq!(detail_of(&long).chars().count(), DETAIL_MAX_CHARS);
}

#[test]
fn a_source_git_cannot_answer_has_no_fingerprint() {
	assert_eq!(source_fingerprint("/no/such/loop-lab-workspace"), "");
}

#[test]
fn the_hook_watches_a_run_from_its_start_to_its_settle() {
	let hook = LedgerHook::new("root", &ModelSpec::default());
	assert!(hook.observes(StepEventKind::RunStart));
	assert!(hook.observes(StepEventKind::RunSettled));
	assert!(hook.observes(StepEventKind::ToolDispatch));
	assert!(!hook.observes(StepEventKind::CompletionDispatch));
}

#[sqlx::test]
async fn a_call_that_reports_no_cost_is_stored_unpriced_and_an_old_row_is_judged_by_its_cost(
	pool: SqlitePool,
) {
	let store = app(pool);
	let session = store.session(Some(1)).await.unwrap();
	store
		.model_request(session, "root", "z-ai/glm-5.3", &usage(0.5), Duration::ZERO)
		.await
		.unwrap();
	// A reported zero is a price: the provider said this call costs nothing.
	store
		.model_request(session, "root", "z-ai/glm-5.3", &usage(0.0), Duration::ZERO)
		.await
		.unwrap();
	store
		.model_request(
			session,
			"root",
			"z-ai/glm-5.3",
			&TurnUsageSummary::default(),
			Duration::ZERO,
		)
		.await
		.unwrap();
	// A row written before the column was kept: only its cost of 0 hints that no price came.
	sqlx::query(
		r#"
		INSERT INTO model_requests
			(session_id, agent, model, input_tokens, output_tokens, reasoning_tokens,
			 cached_tokens, cost_usd, latency_ms, recorded_at)
		VALUES (?1, ?2, ?3, 10, 5, 0, 0, 0.0, 0, ?4)
		"#,
	)
	.bind(session)
	.bind("root")
	.bind("z-ai/glm-5.3")
	.bind(now())
	.execute(&store.pool)
	.await
	.unwrap();

	let mut spent = store.usage(session).await.unwrap().spent;
	assert_eq!(spent.len(), 1);
	let line = spent.pop().unwrap();
	assert_eq!(
		(line.calls, line.cost > 0.0, line.unpriced),
		(4, true, 2),
		"the new row that named no price, and the old one with only a zero in it"
	);
	let all = store.lifetime().await.unwrap();
	assert_eq!((all.calls, all.unpriced), (4, 2));
	assert!(
		(all.cost - 0.5).abs() < 1e-12,
		"the total still sums what was reported"
	);
	let models = store.by_model().await.unwrap();
	assert_eq!(
		models
			.iter()
			.map(|m| (m.calls, m.unpriced))
			.collect::<Vec<_>>(),
		[(4, 2)]
	);
}

#[sqlx::test]
async fn a_tool_run_carries_the_price_its_tool_published_and_a_refusal_carries_none(
	pool: SqlitePool,
) {
	let store = app(pool);
	let session = store.session(Some(1)).await.unwrap();
	store
		.tool_run(
			session,
			ToolCall {
				agent: "root",
				tool: "image_gen",
				class: "other",
				outcome: Outcome::Ok,
				asked_user: true,
				duration: Some(Duration::from_secs(9)),
				cost: Some(0.010),
			},
		)
		.await
		.unwrap();
	store
		.tool_run(
			session,
			ToolCall {
				agent: "root",
				tool: "shell",
				class: "run",
				outcome: Outcome::Denied,
				asked_user: false,
				duration: None,
				cost: None,
			},
		)
		.await
		.unwrap();
	let rows = sqlx::query!(r#"SELECT tool, outcome, cost_usd FROM tool_runs"#)
		.fetch_all(&store.pool)
		.await
		.unwrap();
	assert_eq!(rows.len(), 2);
	let priced = rows.iter().find(|row| row.tool == "image_gen").unwrap();
	assert_eq!(
		(priced.outcome.as_str(), priced.cost_usd),
		("ok", Some(0.010)),
		"the price lands on the run that earned it"
	);
	let refused = rows.iter().find(|row| row.tool == "shell").unwrap();
	assert_eq!(
		(refused.outcome.as_str(), refused.cost_usd),
		("denied", None)
	);
}

#[test]
fn the_ledger_takes_what_a_tool_published_about_its_own_cost() {
	assert!(published_cost(None).is_none(), "no call, nothing published");
	let mut ctx = ToolContext::new();
	assert!(
		published_cost(Some(&ctx)).is_none(),
		"a tool that prices nothing publishes nothing"
	);
	ctx.insert_result(ToolCostUsd(0.010)).unwrap();
	assert_eq!(published_cost(Some(&ctx)), Some(0.010));
}
