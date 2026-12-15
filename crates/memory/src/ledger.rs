//! The ledger: what each model call took and what each tool call did, written from a hook that
//! rides on every agent.
//!
//! It holds counts and names, never a prompt, a reply, or a file's contents. A ledger that cannot
//! be written is dropped for the rest of the run; it never stops the run.

use std::{
	borrow::Cow,
	collections::HashMap,
	sync::{Arc, LazyLock, Mutex},
	time::{Duration, Instant},
};

use rig::{
	agent::{
		AgentHook, CompletionCallAction, CompletionCallEvent, DispatchAction, DispatchEvent,
		HookContext, ModelTurnAction, ModelTurnFinished, OutcomeAction, OutcomeEvent,
		RunSettled, RunStart, RunStartAction, Scratchpad, SettledOutcome, StepEventKind,
	},
	effect::{Answered, EffectId, EffectKind},
	tool::ToolContext,
};

use refinery_base::{
	ModelSpec, SHELL, ToolCostUsd, TurnUsageSummary, class_of,
	session::current_interactive_session,
};

use super::{Outcome, Store, fail, now, open_store};

/// What one agent's model calls took in one session.
pub struct Spent {
	pub agent: String,
	pub model: String,
	pub calls: i64,
	pub input: i64,
	pub output: i64,
	pub reasoning: i64,
	pub cached: i64,
	pub cost: f64,
	/// How many of the calls carry no price at all, so the dollars next to them are not the
	/// whole of what they took.
	pub unpriced: i64,
}

/// How one agent's tool calls ended in one session.
pub struct Ran {
	pub agent: String,
	pub ok: i64,
	pub error: i64,
	pub denied: i64,
	pub asked: i64,
}

/// A tool that was refused in a session, and how many times.
pub struct Refused {
	pub tool: String,
	pub count: i64,
}

/// One session's ledger, for `/usage`.
#[derive(Default)]
pub struct Usage {
	pub spent: Vec<Spent>,
	pub ran: Vec<Ran>,
	pub refused: Vec<Refused>,
}

/// What the whole file holds, across every workspace and run.
pub struct Lifetime {
	pub sessions: i64,
	pub calls: i64,
	pub input: i64,
	pub output: i64,
	pub cost: f64,
	/// How many calls in the file say no price was reported for them, so `cost` is not the
	/// whole of what they took.
	pub unpriced: i64,
	pub tools: i64,
	pub denied: i64,
}

/// One model's calls over the whole file.
pub struct ByModel {
	pub model: String,
	pub calls: i64,
	pub cost: f64,
	/// How many of the model's calls carry no price.
	pub unpriced: i64,
}

/// One settled run, as it is written.
pub struct Attempt<'a> {
	/// The run's own id, so a second hook on the same run cannot write it twice.
	pub run_id: &'a str,
	pub session: i64,
	/// `root`, or the label of the worker it rode on.
	pub agent: &'a str,
	/// `root`, `worker`, or `briefed`.
	pub kind: &'a str,
	pub model: &'a str,
	/// `ok` or `error`.
	pub outcome: &'a str,
	/// Why it ended in an error, one bounded line. Never a reply.
	pub detail: &'a str,
	/// What the workspace's source was when the attempt ran.
	pub source_fingerprint: &'a str,
	pub started_at: &'a str,
	pub ended_at: &'a str,
}

/// One attempt as the file holds it.
pub struct AttemptRecord {
	pub id: i64,
	pub agent: String,
	pub kind: String,
	pub model: String,
	pub outcome: String,
	pub detail: String,
	pub source_fingerprint: String,
	pub started_at: String,
	pub ended_at: String,
}

/// How much of why a run failed is kept: one line, bounded.
const DETAIL_MAX_CHARS: usize = 240;

/// Why a run failed, as one bounded line.
fn detail_of(error: &str) -> String {
	let line = error
		.lines()
		.map(str::trim)
		.find(|line| !line.is_empty())
		.unwrap_or("");
	line.chars().take(DETAIL_MAX_CHARS).collect()
}

/// One `git` answer in `workspace`, trimmed; `None` when git could not answer.
fn git(workspace: &str, args: &[&str]) -> Option<String> {
	let mut git = std::process::Command::new("git");
	// git is not told this run's keys: it inherits only what
	// [`refinery_base::keys::child_environment`] keeps.
	git.env_clear();
	git.envs(refinery_base::keys::child_environment());
	let output = git.arg("-C").arg(workspace).args(args).output().ok()?;
	if !output.status.success() {
		return None;
	}
	Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// What this workspace's source was when this process first asked: its `HEAD`, with
/// `-dirty` when the tree has uncommitted changes.
///
/// Computed once per workspace. An attempt records what it ran against, so a later reader
/// can tell which code a run actually saw instead of guessing from when it happened.
fn source_fingerprint(workspace: &str) -> String {
	static CACHE: LazyLock<Mutex<HashMap<String, String>>> =
		LazyLock::new(|| Mutex::new(HashMap::new()));
	let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
	if let Some(fingerprint) = cache.get(workspace) {
		return fingerprint.clone();
	}
	let head = git(workspace, &["rev-parse", "HEAD"]);
	let dirty = git(workspace, &["status", "--porcelain"]).is_some_and(|out| !out.is_empty());
	let fingerprint = match head {
		Some(head) if dirty => format!("{head}-dirty"),
		Some(head) => head,
		None => String::new(),
	};
	cache.insert(workspace.to_string(), fingerprint.clone());
	fingerprint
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
	/// What the tool's own run charged, when the tool priced itself; `None` when nobody did.
	pub cost: Option<f64>,
}

impl Store {
	/// The ledger's row for a tab of this run, made the first time the tab records. A run with
	/// no tab, a headless one, shares the row of tab 0.
	pub fn session<'a>(
		&'a self,
		tab: Option<u64>,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<i64>> {
		std::boxed::Box::pin(self.session_chain(tab))
	}

	async fn session_chain(&self, tab: Option<u64>) -> sqlx::Result<i64> {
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

	/// One model call: what it took, and whether the provider priced it at all.
	pub async fn model_request(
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
				 cached_tokens, cost_usd, cost_reported, latency_ms, recorded_at)
			VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
			"#,
			session,
			agent,
			model,
			usage.input_tokens.unwrap_or(0) as i64,
			usage.output_tokens.unwrap_or(0) as i64,
			usage.reasoning_tokens.unwrap_or(0) as i64,
			usage.cached_tokens.unwrap_or(0) as i64,
			usage.turn_cost.unwrap_or(0.0),
			usage.turn_cost.is_some(),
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
				(session_id, agent, tool, class, outcome, asked_user, duration_ms, cost_usd,
				 recorded_at)
			VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
			"#,
			session,
			call.agent,
			call.tool,
			call.class,
			call.outcome as Outcome,
			call.asked_user,
			call.duration.map(millis),
			call.cost,
			now()
		)
		.execute(&self.pool)
		.await?;
		Ok(())
	}

	/// What a session's model calls took, how its tool calls ended, and what was refused.
	pub fn usage<'a>(
		&'a self,
		session: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Usage>> {
		std::boxed::Box::pin(self.usage_chain(session))
	}

	async fn usage_chain(&self, session: i64) -> sqlx::Result<Usage> {
		// A call is unpriced when its row says so, or when it was written before the column
		// was kept and its cost of 0 may stand for a price nobody reported.
		let spent = sqlx::query_as!(
			Spent,
			r#"
			SELECT agent, model,
			       count(*) AS "calls: i64",
			       sum(input_tokens) AS "input: i64",
			       sum(output_tokens) AS "output: i64",
			       sum(reasoning_tokens) AS "reasoning: i64",
			       sum(cached_tokens) AS "cached: i64",
			       sum(cost_usd) AS "cost: f64",
			       sum((cost_reported = 0)
			           OR (cost_reported IS NULL AND cost_usd = 0.0)) AS "unpriced: i64"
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
	pub fn lifetime<'a>(&'a self) -> refinery_base::BoxedFuture<'a, sqlx::Result<Lifetime>> {
		std::boxed::Box::pin(self.lifetime_chain())
	}

	async fn lifetime_chain(&self) -> sqlx::Result<Lifetime> {
		sqlx::query_as!(
			Lifetime,
			r#"
			SELECT
				(SELECT count(DISTINCT session_id) FROM model_requests) AS "sessions: i64",
				(SELECT count(*) FROM model_requests) AS "calls: i64",
				(SELECT coalesce(sum(input_tokens), 0) FROM model_requests) AS "input: i64",
				(SELECT coalesce(sum(output_tokens), 0) FROM model_requests) AS "output: i64",
				(SELECT coalesce(sum(cost_usd), 0.0) FROM model_requests) AS "cost: f64",
				(SELECT coalesce(sum((cost_reported = 0)
				                      OR (cost_reported IS NULL AND cost_usd = 0.0)), 0)
				 FROM model_requests) AS "unpriced: i64",
				(SELECT count(*) FROM tool_runs) AS "tools: i64",
				(SELECT count(*) FROM tool_runs WHERE outcome = 'denied') AS "denied: i64"
			"#,
		)
		.fetch_one(&self.pool)
		.await
	}

	/// One settled run: what it ran as, how it ended, and the source it ran against.
	///
	/// Written once per run; a second write for the same `run_id` is dropped rather than
	/// failing, so a stacked hook cannot turn a duplicate into a lost ledger.
	pub async fn attempt(&self, attempt: Attempt<'_>) -> sqlx::Result<()> {
		sqlx::query!(
			r#"
			INSERT INTO attempts
				(run_id, session_id, agent, kind, model, outcome, detail, source_fingerprint,
				 started_at, ended_at)
			VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
			ON CONFLICT (run_id) DO NOTHING
			"#,
			attempt.run_id,
			attempt.session,
			attempt.agent,
			attempt.kind,
			attempt.model,
			attempt.outcome,
			attempt.detail,
			attempt.source_fingerprint,
			attempt.started_at,
			attempt.ended_at
		)
		.execute(&self.pool)
		.await?;
		Ok(())
	}

	/// The most recent attempts in the file, newest first.
	pub fn recent_attempts<'a>(
		&'a self,
		limit: i64,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<AttemptRecord>>> {
		std::boxed::Box::pin(self.recent_attempts_chain(limit))
	}

	async fn recent_attempts_chain(&self, limit: i64) -> sqlx::Result<Vec<AttemptRecord>> {
		sqlx::query_as!(
			AttemptRecord,
			r#"
			SELECT id, agent, kind, model, outcome, detail, source_fingerprint, started_at,
			       ended_at
			FROM attempts
			ORDER BY id DESC
			LIMIT ?1
			"#,
			limit
		)
		.fetch_all(&self.pool)
		.await
	}

	/// Which models the file's calls went to, the most costly first.
	pub fn by_model<'a>(
		&'a self,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<Vec<ByModel>>> {
		std::boxed::Box::pin(self.by_model_chain())
	}

	async fn by_model_chain(&self) -> sqlx::Result<Vec<ByModel>> {
		sqlx::query_as!(
			ByModel,
			r#"
			SELECT model,
			       count(*) AS "calls: i64",
			       sum(cost_usd) AS "cost: f64",
			       sum((cost_reported = 0)
			           OR (cost_reported IS NULL AND cost_usd = 0.0)) AS "unpriced: i64"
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

/// When this run began, so a settled attempt can say how long it took.
#[derive(Clone, Default)]
struct RunBegan {
	started_at: String,
}

/// What the hooks have seen of a run's tool calls, by dispatch. The permission hook and the
/// ledger hook share it through the run's scratchpad.
#[derive(Clone, Default)]
pub struct ToolMarks(HashMap<u64, ToolMark>);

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
	pub fn permitted(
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

/// What the tool published about what its own run cost, when it priced itself. A tool that
/// prices nothing publishes nothing, and the row keeps no cost, the same as a refusal.
fn published_cost(context: Option<&ToolContext>) -> Option<f64> {
	context?
		.result::<ToolCostUsd>()
		.ok()
		.flatten()
		.map(|cost| cost.0)
}

// ---------------------------------------------------------------------------------------
// The hook
// ---------------------------------------------------------------------------------------

/// Rides on every agent, the root's and each worker's, and writes what the run takes and does.
pub struct LedgerHook {
	/// `root`, or the label of the worker it rides on: a role, or a side's own name in a game.
	agent: Cow<'static, str>,
	/// What kind of run it rides on: `root`, `worker`, or `briefed`.
	kind: &'static str,
	model: String,
}

impl LedgerHook {
	pub fn new(agent: impl Into<Cow<'static, str>>, model: &ModelSpec) -> Self {
		Self::with_kind(agent, "worker", model)
	}

	/// The same, naming what kind of run it rides on, so an attempt says what was tried.
	pub fn with_kind(
		agent: impl Into<Cow<'static, str>>,
		kind: &'static str,
		model: &ModelSpec,
	) -> Self {
		Self {
			agent: agent.into(),
			kind,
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

	/// One tool call, carrying what the tool priced its own run at, when it did.
	async fn tool_call(&self, mark: ToolMark, outcome: Outcome, cost: Option<f64>) {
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
					cost,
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

	/// The run is over: record what it ran as, how it ended, and the source it ran against.
	async fn attempt(&self, ctx: &HookContext, event: RunSettled<'_>) {
		let Some((store, session)) = self.row().await else {
			return;
		};
		let (outcome, detail) = match event.outcome {
			SettledOutcome::Response(_) => ("ok", String::new()),
			SettledOutcome::Error(error) => ("error", detail_of(error)),
		};
		let started_at = ctx
			.scratchpad()
			.get::<RunBegan>()
			.map(|began| began.started_at.clone())
			.unwrap_or_else(now);
		let ended_at = now();
		let run_id = ctx.run_id().to_string();
		let fingerprint = source_fingerprint(&store.workspace);
		if let Err(error) = store
			.attempt(Attempt {
				run_id: &run_id,
				session,
				agent: &self.agent,
				kind: self.kind,
				model: &self.model,
				outcome,
				detail: &detail,
				source_fingerprint: &fingerprint,
				started_at: &started_at,
				ended_at: &ended_at,
			})
			.await
		{
			fail("a settled run could not be recorded in it", error);
		}
	}

	/// The calls a hook refused since the last look. They get no outcome of their own.
	async fn write_refused(&self, pad: &Scratchpad) {
		for mark in ToolMarks::waiting(pad) {
			self.tool_call(mark, Outcome::Denied, None).await;
		}
	}
}

impl AgentHook for LedgerHook {
	fn name(&self) -> Option<String> {
		Some("memory_ledger".to_string())
	}

	fn observes(&self, kind: StepEventKind) -> bool {
		matches!(
			kind,
			StepEventKind::ToolDispatch | StepEventKind::RunStart | StepEventKind::RunSettled
		)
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
			self.tool_call(
				mark,
				outcome_of(event.outcome),
				published_cost(event.tool_context()),
			)
			.await;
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

	async fn on_run_start(&self, ctx: &HookContext, _event: RunStart<'_>) -> RunStartAction {
		ctx.scratchpad().insert(RunBegan { started_at: now() });
		RunStartAction::Continue
	}

	async fn on_run_settled(&self, ctx: &HookContext, event: RunSettled<'_>) {
		self.write_refused(ctx.scratchpad()).await;
		self.attempt(ctx, event).await;
	}
}

#[cfg(test)]
mod tests;
