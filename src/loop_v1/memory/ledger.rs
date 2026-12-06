//! The ledger: what each model call took and what each tool call did, written from a hook that
//! rides on every agent.
//!
//! It holds counts and names, never a prompt, a reply, or a file's contents. A ledger that cannot
//! be written is dropped for the rest of the run; it never stops the run.

use std::{
	borrow::Cow,
	collections::HashMap,
	sync::Arc,
	time::{Duration, Instant},
};

use rig::{
	agent::{
		AgentHook, CompletionCallAction, CompletionCallEvent, DispatchAction, DispatchEvent,
		HookContext, ModelTurnAction, ModelTurnFinished, OutcomeAction, OutcomeEvent,
		RunSettled, Scratchpad, StepEventKind,
	},
	effect::{Answered, EffectId, EffectKind},
};

use crate::loop_v1::{
	model::{ModelSpec, TurnUsageSummary},
	tools::{
		permissions::{SHELL, class_of},
		workspace::current_interactive_session,
	},
};

use super::{Outcome, Store, fail, now, open_store};

/// What one agent's model calls took in one session.
pub(crate) struct Spent {
	pub agent: String,
	pub model: String,
	pub calls: i64,
	pub input: i64,
	pub output: i64,
	pub reasoning: i64,
	pub cached: i64,
	pub cost: f64,
}

/// How one agent's tool calls ended in one session.
pub(crate) struct Ran {
	pub agent: String,
	pub ok: i64,
	pub error: i64,
	pub denied: i64,
	pub asked: i64,
}

/// A tool that was refused in a session, and how many times.
pub(crate) struct Refused {
	pub tool: String,
	pub count: i64,
}

/// One session's ledger, for `/usage`.
#[derive(Default)]
pub(crate) struct Usage {
	pub spent: Vec<Spent>,
	pub ran: Vec<Ran>,
	pub refused: Vec<Refused>,
}

/// What the whole file holds, across every workspace and run.
pub(crate) struct Lifetime {
	pub sessions: i64,
	pub calls: i64,
	pub input: i64,
	pub output: i64,
	pub cost: f64,
	pub tools: i64,
	pub denied: i64,
}

/// One model's calls over the whole file.
pub(crate) struct ByModel {
	pub model: String,
	pub calls: i64,
	pub cost: f64,
}

/// A duration as the ledger keeps it.
fn millis(took: Duration) -> i64 {
	took.as_millis().min(i64::MAX as u128) as i64
}

/// One tool call, as the ledger keeps it.
pub(crate) struct ToolCall<'a> {
	/// `root`, or the role of the worker that made the call.
	pub agent: &'a str,
	pub tool: &'a str,
	pub class: &'a str,
	pub outcome: Outcome,
	pub asked_user: bool,
	/// `None` when the call was refused before it could start.
	pub duration: Option<Duration>,
}

impl Store {
	/// The ledger's row for a tab of this run, made the first time the tab records. A run with
	/// no tab, a headless one, shares the row of tab 0.
	pub(crate) async fn session(&self, tab: Option<u64>) -> sqlx::Result<i64> {
		let mut sessions = self.sessions.lock().await;
		if let Some(id) = sessions.get(&tab) {
			return Ok(*id);
		}
		let row = sqlx::query!(
			r#"INSERT INTO sessions (tab, pid, workspace, opened_at) VALUES (?1, ?2, ?3, ?4) RETURNING id"#,
			tab.unwrap_or(0) as i64,
			std::process::id() as i64,
			self.workspace,
			now()
		)
		.fetch_one(&self.pool)
		.await?;
		sessions.insert(tab, row.id);
		Ok(row.id)
	}

	/// One model call: what it took.
	pub(crate) async fn model_request(
		&self,
		session: i64,
		agent: &str,
		model: &str,
		usage: &TurnUsageSummary,
		latency: Duration,
	) -> sqlx::Result<()> {
		sqlx::query!(
			r#"
			INSERT INTO model_requests
				(session_id, agent, model, input_tokens, output_tokens, reasoning_tokens,
				 cached_tokens, cost_usd, latency_ms, recorded_at)
			VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
			"#,
			session,
			agent,
			model,
			usage.input_tokens.unwrap_or(0) as i64,
			usage.output_tokens.unwrap_or(0) as i64,
			usage.reasoning_tokens.unwrap_or(0) as i64,
			usage.cached_tokens.unwrap_or(0) as i64,
			usage.turn_cost.unwrap_or(0.0),
			millis(latency),
			now()
		)
		.execute(&self.pool)
		.await?;
		Ok(())
	}

	/// One tool call, as [`ToolCall`] describes it.
	pub(crate) async fn tool_run(&self, session: i64, call: ToolCall<'_>) -> sqlx::Result<()> {
		sqlx::query!(
			r#"
			INSERT INTO tool_runs
				(session_id, agent, tool, class, outcome, asked_user, duration_ms, recorded_at)
			VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
			"#,
			session,
			call.agent,
			call.tool,
			call.class,
			call.outcome as Outcome,
			call.asked_user,
			call.duration.map(millis),
			now()
		)
		.execute(&self.pool)
		.await?;
		Ok(())
	}

	/// What a session's model calls took, how its tool calls ended, and what was refused.
	pub(crate) async fn usage(&self, session: i64) -> sqlx::Result<Usage> {
		let spent = sqlx::query_as!(
			Spent,
			r#"
			SELECT agent, model,
			       count(*) AS "calls: i64",
			       sum(input_tokens) AS "input: i64",
			       sum(output_tokens) AS "output: i64",
			       sum(reasoning_tokens) AS "reasoning: i64",
			       sum(cached_tokens) AS "cached: i64",
			       sum(cost_usd) AS "cost: f64"
			FROM model_requests
			WHERE session_id = ?1
			GROUP BY agent, model
			ORDER BY agent, model
			"#,
			session
		)
		.fetch_all(&self.pool)
		.await?;
		let ran = sqlx::query_as!(
			Ran,
			r#"
			SELECT agent,
			       sum(outcome = 'ok') AS "ok: i64",
			       sum(outcome = 'error') AS "error: i64",
			       sum(outcome = 'denied') AS "denied: i64",
			       sum(asked_user) AS "asked: i64"
			FROM tool_runs
			WHERE session_id = ?1
			GROUP BY agent
			ORDER BY agent
			"#,
			session
		)
		.fetch_all(&self.pool)
		.await?;
		let refused = sqlx::query_as!(
			Refused,
			r#"
			SELECT tool, count(*) AS "count: i64"
			FROM tool_runs
			WHERE session_id = ?1 AND outcome = 'denied'
			GROUP BY tool
			ORDER BY count(*) DESC, tool
			"#,
			session
		)
		.fetch_all(&self.pool)
		.await?;
		Ok(Usage {
			spent,
			ran,
			refused,
		})
	}

	/// What every run in the file has taken.
	pub(crate) async fn lifetime(&self) -> sqlx::Result<Lifetime> {
		sqlx::query_as!(
			Lifetime,
			r#"
			SELECT
				(SELECT count(DISTINCT session_id) FROM model_requests) AS "sessions: i64",
				(SELECT count(*) FROM model_requests) AS "calls: i64",
				(SELECT coalesce(sum(input_tokens), 0) FROM model_requests) AS "input: i64",
				(SELECT coalesce(sum(output_tokens), 0) FROM model_requests) AS "output: i64",
				(SELECT coalesce(sum(cost_usd), 0.0) FROM model_requests) AS "cost: f64",
				(SELECT count(*) FROM tool_runs) AS "tools: i64",
				(SELECT count(*) FROM tool_runs WHERE outcome = 'denied') AS "denied: i64"
			"#,
		)
		.fetch_one(&self.pool)
		.await
	}

	/// Which models the file's calls went to, the most costly first.
	pub(crate) async fn by_model(&self) -> sqlx::Result<Vec<ByModel>> {
		sqlx::query_as!(
			ByModel,
			r#"
			SELECT model, count(*) AS "calls: i64", sum(cost_usd) AS "cost: f64"
			FROM model_requests
			GROUP BY model
			ORDER BY sum(cost_usd) DESC, model
			"#,
		)
		.fetch_all(&self.pool)
		.await
	}
}

// ---------------------------------------------------------------------------------------
// What the hooks share about a run
// ---------------------------------------------------------------------------------------

/// When this run's model call went out.
#[derive(Clone, Default)]
struct ModelCall {
	started: Option<Instant>,
}

/// What the hooks have seen of a run's tool calls, by dispatch. The permission hook and the
/// ledger hook share it through the run's scratchpad.
#[derive(Clone, Default)]
pub(crate) struct ToolMarks(HashMap<u64, ToolMark>);

#[derive(Clone, Default)]
pub(crate) struct ToolMark {
	/// When the call was let through, which is when it starts.
	started: Option<Instant>,
	tool: String,
	class: &'static str,
	asked: bool,
	denied: bool,
}

impl ToolMarks {
	/// The permission hook's word on a call: its class, whether the user was put to the question,
	/// and whether it was refused. A refused call never gets an outcome, so this is the only
	/// place it is learned from.
	pub(crate) fn permitted(
		pad: &Scratchpad,
		id: EffectId,
		tool: &str,
		class: &'static str,
		asked: bool,
		refused: bool,
	) {
		pad.update(|marks: &mut Self| {
			let mark = marks.0.entry(id.as_u64()).or_default();
			mark.tool = tool.to_string();
			mark.class = class;
			mark.asked = asked;
			mark.denied = refused;
		});
	}

	/// The ledger hook's: the call was let through, and starts now.
	fn started(pad: &Scratchpad, id: EffectId, tool: &str) {
		pad.update(|marks: &mut Self| {
			let mark = marks.0.entry(id.as_u64()).or_default();
			if mark.tool.is_empty() {
				mark.tool = tool.to_string();
			}
			mark.started = Some(Instant::now());
		});
	}

	/// The call's mark, taken out: it has an outcome now.
	fn took(pad: &Scratchpad, id: EffectId) -> Option<ToolMark> {
		pad.update(|marks: &mut Self| marks.0.remove(&id.as_u64()))
	}

	/// Every mark still waiting has none coming: the call was refused.
	fn waiting(pad: &Scratchpad) -> Vec<ToolMark> {
		pad.update(|marks: &mut Self| {
			std::mem::take(&mut marks.0)
				.into_iter()
				.filter(|(_, mark)| mark.denied)
				.map(|(_, mark)| mark)
				.collect()
		})
	}
}

/// How a tool call ended, from its outcome.
fn outcome_of(outcome: &Result<Answered, rig::ErrorReport>) -> Outcome {
	match outcome {
		Ok(Answered::ToolResult { result }) if !result.is_error() => Outcome::Ok,
		_ => Outcome::Error,
	}
}

// ---------------------------------------------------------------------------------------
// The hook
// ---------------------------------------------------------------------------------------

/// Rides on every agent, the root's and each worker's, and writes what the run takes and does.
pub(crate) struct LedgerHook {
	/// `root`, or the label of the worker it rides on: a role, or a side's own name in a game.
	agent: Cow<'static, str>,
	model: String,
}

impl LedgerHook {
	pub(crate) fn new(agent: impl Into<Cow<'static, str>>, model: &ModelSpec) -> Self {
		Self {
			agent: agent.into(),
			model: model.as_str().to_string(),
		}
	}

	/// The open file and this tab's row in it, for a write. `None` when there is none to write to.
	async fn row(&self) -> Option<(Arc<Store>, i64)> {
		let store = open_store()?;
		match store.session(current_interactive_session()).await {
			Ok(session) => Some((store, session)),
			Err(error) => {
				fail("a row for this tab could not be made in it", error);
				None
			}
		}
	}

	/// One model call, timed from when its request went out.
	async fn model_call(&self, usage: &TurnUsageSummary, started: Option<Instant>) {
		let (Some((store, session)), Some(started)) = (self.row().await, started) else {
			return;
		};
		if let Err(error) = store
			.model_request(session, &self.agent, &self.model, usage, started.elapsed())
			.await
		{
			fail("a model call could not be recorded in it", error);
		}
	}

	/// One tool call.
	async fn tool_call(&self, mark: ToolMark, outcome: Outcome) {
		let Some((store, session)) = self.row().await else {
			return;
		};
		// The shell asks inside the tool, where no hook sees it.
		let asked =
			mark.asked || (mark.tool == SHELL && current_interactive_session().is_some());
		let class = if mark.class.is_empty() {
			class_of(&mark.tool).map_or("other", |class| class.label())
		} else {
			mark.class
		};
		let took = mark.started.map(|started| started.elapsed());
		if let Err(error) = store
			.tool_run(
				session,
				ToolCall {
					agent: &self.agent,
					tool: &mark.tool,
					class,
					outcome,
					asked_user: asked,
					duration: took,
				},
			)
			.await
		{
			fail(
				&format!("a call of `{}` could not be recorded in it", mark.tool),
				error,
			);
		}
	}

	/// The calls a hook refused since the last look. They get no outcome of their own.
	async fn write_refused(&self, pad: &Scratchpad) {
		for mark in ToolMarks::waiting(pad) {
			self.tool_call(mark, Outcome::Denied).await;
		}
	}
}

impl AgentHook for LedgerHook {
	fn name(&self) -> Option<String> {
		Some("memory_ledger".to_string())
	}

	fn observes(&self, kind: StepEventKind) -> bool {
		matches!(kind, StepEventKind::ToolDispatch)
	}

	async fn on_completion_call(
		&self,
		ctx: &HookContext,
		_event: CompletionCallEvent<'_>,
	) -> CompletionCallAction {
		ctx.scratchpad().insert(ModelCall {
			started: Some(Instant::now()),
		});
		CompletionCallAction::continue_run()
	}

	async fn on_dispatch(
		&self,
		ctx: &HookContext,
		event: DispatchEvent<'_>,
	) -> DispatchAction {
		if let EffectKind::ToolCall { name, .. } = event.kind {
			ToolMarks::started(ctx.scratchpad(), event.id, name);
		}
		DispatchAction::proceed()
	}

	async fn on_outcome(&self, ctx: &HookContext, event: OutcomeEvent<'_>) -> OutcomeAction {
		if let Some(mark) = ToolMarks::took(ctx.scratchpad(), event.id) {
			self.tool_call(mark, outcome_of(event.outcome)).await;
		}
		OutcomeAction::proceed()
	}

	async fn on_model_turn_finished(
		&self,
		ctx: &HookContext,
		event: ModelTurnFinished<'_>,
	) -> ModelTurnAction {
		self.write_refused(ctx.scratchpad()).await;
		let started = ctx
			.scratchpad()
			.get::<ModelCall>()
			.and_then(|call| call.started);
		self.model_call(&TurnUsageSummary::from_usage(&event.usage), started)
			.await;
		ModelTurnAction::continue_run()
	}

	async fn on_run_settled(&self, ctx: &HookContext, _event: RunSettled<'_>) {
		self.write_refused(ctx.scratchpad()).await;
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use rig::agent::Scratchpad;
	use rig::effect::EffectId;
	use sqlx::SqlitePool;
	use sqlx::sqlite::SqlitePoolOptions;

	use super::*;
	use crate::loop_v1::memory::{TAKEN, install_for_tests, reset_for_tests};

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
		assert_eq!(
			(analyst.agent.as_str(), analyst.calls, analyst.input),
			("analyst", 1, 1_000)
		);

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
		)
		.await;
		assert!(crate::loop_v1::memory::take_notice().is_none());

		// One connection, so every call sees the same in-memory file.
		let pool = SqlitePoolOptions::new()
			.max_connections(1)
			.connect("sqlite::memory:")
			.await
			.unwrap();
		sqlx::migrate!().run(&pool).await.unwrap();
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
}
