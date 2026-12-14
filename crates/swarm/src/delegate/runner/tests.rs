use std::{
	collections::VecDeque,
	sync::{
		Arc,
		atomic::{AtomicUsize, Ordering::SeqCst},
	},
	time::Duration,
};

use rig::{
	AgentBuilder,
	tool::{Tool, ToolContext, server::ToolServer},
};
use tokio::{
	io::{AsyncReadExt, AsyncWriteExt},
	net::{TcpListener, TcpStream},
	sync::watch,
};

use super::*;
use crate::delegate::COUNTER_TEST_LOCK;
use refinery_base::ModelSpec;
use refinery_base::dotenv::Env;
use refinery_budget::{
	BudgetConfig, BudgetEnforcementHook, RetryCarry, SharedBudget, SubagentRunLimits,
};
use refinery_models::model::client;

/// A server on this machine that takes every connection and never answers one, and says how
/// many it took.
fn silent() -> (String, Arc<AtomicUsize>) {
	let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
	let base = format!("http://{}/v1", listener.local_addr().expect("its address"));
	let asks = Arc::new(AtomicUsize::new(0));
	let counted = Arc::clone(&asks);
	std::thread::spawn(move || {
		for stream in listener.incoming().flatten() {
			counted.fetch_add(1, SeqCst);
			// Held open and never answered, until this test is long over.
			std::thread::spawn(move || {
				std::thread::sleep(Duration::from_secs(60));
				drop(stream);
			});
		}
	});
	(base, asks)
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn a_prompt_whose_reply_never_comes_is_asked_once_more() {
	let _guard = COUNTER_TEST_LOCK
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	let (base, asks) = silent();
	let env = Env::from_toml_str(&format!(
		"personal = \"not-a-key\"\nprovider = \"compatible\"\nor_url = \"{base}\"\n\
		 reply_timeout = 1"
	))
	.expect("a configuration");
	let agent = AgentBuilder::new(client(&env, &env.model))
		.preamble("short".to_string())
		.build();
	let (_cancel_tx, cancel_rx) = watch::channel(false);

	let outcome = prompt_with_retries(
		&agent,
		"why is the gate red".to_string(),
		cancel_rx,
		usize::MAX,
		env.reply_limit(),
	)
	.await;

	let Err(WorkerFailure::Failed(error)) = outcome else {
		panic!("a server that never answers fails the run, not {outcome:?}");
	};
	assert!(error.contains("error sending request"), "{error}");
	// The first ask ran out of time, and one more did too. A quick error is asked four times
	// more; a reply that never comes would take the whole limit each time.
	assert_eq!(asks.load(SeqCst), 2);
}

/// One temporary git repository on `main`, with its identity set, holding one commit.
fn temp_repo() -> (std::path::PathBuf, String) {
	use std::sync::atomic::AtomicUsize;
	static REPO: AtomicUsize = AtomicUsize::new(1);
	let dir = std::env::temp_dir().join(format!(
		"loop_empty_branch_{}_{}",
		std::process::id(),
		REPO.fetch_add(1, SeqCst)
	));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).expect("scratch repo dir");
	run_git(&dir, &["init", "-b", "main"]).expect("git init");
	run_git(&dir, &["config", "user.name", "test"]).expect("git identity");
	run_git(&dir, &["config", "user.email", "test@example.com"]).expect("git identity");
	std::fs::write(dir.join("lib.rs"), "pub fn seed() -> usize { 1 }\n").expect("seed file");
	run_git(&dir, &["add", "-A"]).expect("stage seed");
	run_git(&dir, &["commit", "--no-gpg-sign", "-m", "seed"]).expect("seed commit");
	let base = run_git(&dir, &["rev-parse", "main"]).expect("base revision");
	(dir, base)
}

#[test]
fn git_counts_the_commits_a_branch_holds_over_its_base() {
	let (dir, base) = temp_repo();
	assert_eq!(
		commits_over_base(&dir, &base, &base),
		Some(0),
		"a branch still on its base holds no commit over it"
	);
	std::fs::write(dir.join("lib.rs"), "pub fn seed() -> usize { 2 }\n").expect("edit");
	run_git(&dir, &["add", "-A"]).expect("stage edit");
	run_git(&dir, &["commit", "--no-gpg-sign", "-m", "work"]).expect("work commit");
	let head = run_git(&dir, &["rev-parse", "main"]).expect("head revision");
	assert_eq!(
		commits_over_base(&dir, &base, &head),
		Some(1),
		"one landed commit is git's own count"
	);
	assert_eq!(
		commits_over_base(&dir, &base, "not-a-revision"),
		None,
		"git that cannot be asked claims nothing"
	);
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_finished_worker_with_no_commit_over_its_base_is_marked_on_the_record() {
	let _guard = COUNTER_TEST_LOCK
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	let (dir, base) = temp_repo();
	let empty_id = 93_001;
	let worked_id = 93_002;
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		for id in [empty_id, worked_id] {
			records.push(SubagentRecord {
				id,
				role: "polecat".to_string(),
				model: "cheap".to_string(),
				prompt: "empty branch".to_string(),
				status: "completed".to_string(),
				..Default::default()
			});
		}
	}

	// Still on its base: the harness says so on the record.
	mark_empty_branch_over_base(empty_id, &dir, &base, Some(&base));
	let record = get_subagent_record(empty_id).expect("record");
	assert_eq!(record.empty_branch.as_deref(), Some(base.as_str()));

	// One commit over it: a fresh measure of that branch claims nothing.
	std::fs::write(dir.join("lib.rs"), "pub fn seed() -> usize { 2 }\n").expect("edit");
	run_git(&dir, &["add", "-A"]).expect("stage");
	run_git(&dir, &["commit", "--no-gpg-sign", "-m", "work"]).expect("commit");
	let head = run_git(&dir, &["rev-parse", "main"]).expect("head");
	mark_empty_branch_over_base(worked_id, &dir, &base, Some(&head));
	let record = get_subagent_record(worked_id).expect("record");
	assert_eq!(
		record.empty_branch.as_deref(),
		None,
		"a branch with a commit over its base is not marked empty"
	);

	// Git that cannot be asked claims nothing either way.
	mark_empty_branch_over_base(worked_id, &dir, &base, None);
	assert_eq!(
		get_subagent_record(worked_id).expect("record").empty_branch,
		None
	);
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.retain(|r| r.id != empty_id && r.id != worked_id);
	}
	let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------
// A scripted model under the budget hook: what a worker's retry keeps
// ---------------------------------------------------------------------------------------

/// One finished turn whose answer calls `probe`, as the stand-in server prices it: 110 tokens,
/// two cents.
const TOOL_TURN: &str = r#"{"id":"c1","object":"chat.completion","created":0,"model":"cheap","choices":[{"index":0,"finish_reason":"tool_calls","message":{"role":"assistant","content":null,"tool_calls":[{"id":"t1","type":"function","function":{"name":"probe","arguments":"{}"}}]}}],"usage":{"prompt_tokens":100,"completion_tokens":10,"total_tokens":110,"cost":0.02}}"#;

/// One finished turn whose answer is plain text, which ends a run: 90 tokens, two cents.
const TEXT_TURN: &str = r#"{"id":"c2","object":"chat.completion","created":0,"model":"cheap","choices":[{"index":0,"finish_reason":"stop","message":{"role":"assistant","content":"done"}}],"usage":{"prompt_tokens":80,"completion_tokens":10,"total_tokens":90,"cost":0.02}}"#;

/// A server error the classifier calls transient, so the runner begins the prompt again.
const OVERLOADED: &str = r#"{"error":{"message":"the upstream is overloaded","code":500}}"#;

/// One HTTP response for the stand-in server to send.
fn reply(status: &str, body: &str) -> String {
	format!(
		"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
		 Connection: close\r\n\r\n{body}",
		body.len()
	)
}

/// One request as the stand-in server reads it: its head and a body as long as the head says.
async fn read_one_request(stream: &mut TcpStream) {
	let mut seen = Vec::new();
	let mut buffer = [0u8; 8 * 1024];
	loop {
		let read = match stream.read(&mut buffer).await {
			Ok(0) | Err(_) => break,
			Ok(read) => read,
		};
		seen.extend_from_slice(&buffer[..read]);
		let text = String::from_utf8_lossy(&seen);
		let Some((head, body)) = text.split_once("\r\n\r\n") else {
			continue;
		};
		let wanted = head
			.lines()
			.filter_map(|line| line.split_once(':'))
			.find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
			.and_then(|(_, value)| value.trim().parse::<usize>().ok())
			.unwrap_or(0);
		if body.len() >= wanted {
			break;
		}
	}
}

/// The stand-in model server: every request is answered with the next response in `script`,
/// one past the end with a plain text answer, and every request is counted in `asks`.
async fn serve_counting(
	listener: TcpListener,
	script: Arc<std::sync::Mutex<VecDeque<String>>>,
	asks: Arc<AtomicUsize>,
) {
	while let Ok((mut stream, _)) = listener.accept().await {
		read_one_request(&mut stream).await;
		asks.fetch_add(1, SeqCst);
		let next = {
			let mut guard = script.lock().unwrap_or_else(|error| error.into_inner());
			guard.pop_front()
		};
		let response = next.unwrap_or_else(|| reply("200 OK", TEXT_TURN));
		let _ = stream.write_all(response.as_bytes()).await;
		let _ = stream.shutdown().await;
	}
}

/// The tool the stand-in model calls: it answers and does nothing else.
struct Probe;

impl Tool for Probe {
	const NAME: &'static str = "probe";
	type Args = serde_json::Value;
	type Output = String;
	type Error = rig::tool::ToolExecutionError;

	fn description(&self) -> String {
		"answer the probe".to_string()
	}

	fn parameters(&self) -> serde_json::Value {
		serde_json::json!({"type": "object", "properties": {}})
	}

	async fn call(
		&self,
		_context: &mut ToolContext,
		_args: Self::Args,
	) -> Result<String, Self::Error> {
		Ok("probe ok".to_string())
	}
}

/// Where the stand-in server stands, and the counter of what it was asked.
async fn scripted() -> (String, TcpListener, Arc<AtomicUsize>) {
	let listener = TcpListener::bind("127.0.0.1:0")
		.await
		.expect("a port on this machine");
	let base = format!("http://{}/v1", listener.local_addr().expect("its address"));
	let asks = Arc::new(AtomicUsize::new(0));
	(base, listener, asks)
}

/// An env that talks to the stand-in server only.
fn scripted_env(base: &str) -> Env {
	Env::from_toml_str(&format!(
		"personal = \"not-a-key\"\nprovider = \"compatible\"\nor_url = \"{base}\"\n\
		 model = \"cheap\"\nreply_timeout = 5"
	))
	.expect("a configuration")
}

/// The agent a retry runs on: the stand-in model, the `probe` tool, and a subagent budget hook
/// on `budget` with `limits`, whose step events go to `on_event` when one is given and which
/// seeds its attempts from `carry`. Hard stops: `budget` is built with the soft landing off, so
/// a cap ends the run instead of asking for a synthesis.
fn retry_agent(
	env: &Env,
	budget: Arc<SharedBudget>,
	limits: SubagentRunLimits,
	on_event: Option<Arc<dyn Fn(BudgetStepEvent) + Send + Sync>>,
	carry: Arc<RetryCarry>,
) -> rig::agent::Agent {
	let hook = BudgetEnforcementHook::subagent(
		budget,
		limits.clone(),
		None,
		on_event,
		ModelSpec::Cheap,
	)
	.with_retry_carry(carry);
	let server = ToolServer::new().tool(Probe).run();
	AgentBuilder::new(client(env, &env.model))
		.preamble("a scripted worker".to_string())
		.tool_server_handle(server)
		.default_max_turns(limits.max_turns.saturating_add(2))
		.add_hook(hook)
		.build()
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn a_cap_the_attempts_together_pass_stops_the_second_one() {
	let _guard = COUNTER_TEST_LOCK
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	let (base, listener, asks) = scripted().await;
	let script = Arc::new(std::sync::Mutex::new(VecDeque::from(vec![
		reply("200 OK", TOOL_TURN),
		reply("500 Internal Server Error", OVERLOADED),
		reply("200 OK", TOOL_TURN),
	])));
	let server = tokio::spawn(serve_counting(listener, script, Arc::clone(&asks)));
	let env = scripted_env(&base);
	// Two hundred tokens for the whole task. The first attempt spends 110 of them and dies on
	// the server error; the second spends 110 more on its first turn.
	let budget = Arc::new(SharedBudget::new(BudgetConfig {
		soft_landing: false,
		..Default::default()
	}));
	let carry = Arc::new(RetryCarry::default());
	let agent = retry_agent(
		&env,
		Arc::clone(&budget),
		SubagentRunLimits {
			max_turns: 120,
			max_tokens: Some(200),
			max_cost_usd: None,
		},
		None,
		Arc::clone(&carry),
	);
	let (_cancel_tx, cancel_rx) = watch::channel(false);

	carry.arm();
	let outcome = prompt_with_retries(
		&agent,
		"probe once, then say what you saw".to_string(),
		cancel_rx,
		usize::MAX,
		env.reply_limit(),
	)
	.await;
	carry.disarm();
	let asked = asks.load(SeqCst);
	server.abort();

	let Err(WorkerFailure::Failed(error)) = outcome else {
		panic!("a cap both attempts together pass stops the second one, not {outcome:?}");
	};
	assert!(error.contains("token budget reached"), "{error}");
	assert_eq!(
		asked, 3,
		"the second attempt is stopped before its second model call"
	);
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn the_turn_cap_counts_both_attempts_of_a_task() {
	let _guard = COUNTER_TEST_LOCK
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	let (base, listener, asks) = scripted().await;
	let script = Arc::new(std::sync::Mutex::new(VecDeque::from(vec![
		reply("200 OK", TOOL_TURN),
		reply("500 Internal Server Error", OVERLOADED),
		reply("200 OK", TOOL_TURN),
	])));
	let server = tokio::spawn(serve_counting(listener, script, Arc::clone(&asks)));
	let env = scripted_env(&base);
	// Two tool-calling turns for the whole task. The first attempt spends its first turn and
	// dies on the second; the second attempt gets one turn and must be stopped before the
	// third call of the task.
	let budget = Arc::new(SharedBudget::new(BudgetConfig {
		soft_landing: false,
		..Default::default()
	}));
	let carry = Arc::new(RetryCarry::default());
	let agent = retry_agent(
		&env,
		Arc::clone(&budget),
		SubagentRunLimits {
			max_turns: 2,
			max_tokens: None,
			max_cost_usd: None,
		},
		None,
		Arc::clone(&carry),
	);
	let (_cancel_tx, cancel_rx) = watch::channel(false);

	carry.arm();
	let outcome = prompt_with_retries(
		&agent,
		"probe until you are told to stop".to_string(),
		cancel_rx,
		usize::MAX,
		env.reply_limit(),
	)
	.await;
	carry.disarm();
	let asked = asks.load(SeqCst);
	server.abort();

	let Err(WorkerFailure::Failed(error)) = outcome else {
		panic!("a turn cap both attempts together pass stops the run, not {outcome:?}");
	};
	assert!(error.contains("turn budget reached"), "{error}");
	assert_eq!(asked, 3, "the third call of the task is never sent");
}

/// The step telemetry a worker's runner keeps: every turn's spend onto its record, as the
/// status read and the final report read it.
fn record_steps(task_id: usize) -> Arc<dyn Fn(BudgetStepEvent) + Send + Sync> {
	Arc::new(move |ev| {
		if let BudgetStepEvent::TurnFinished {
			turn,
			max_turns,
			usage,
		} = ev
		{
			let _ = record_turn_telemetry(task_id, turn, max_turns, &usage, 0);
		}
	})
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn what_every_attempt_spent_is_read_as_one_spend() {
	let _guard = COUNTER_TEST_LOCK
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	let (base, listener, asks) = scripted().await;
	let script = Arc::new(std::sync::Mutex::new(VecDeque::from(vec![
		reply("200 OK", TOOL_TURN),
		reply("500 Internal Server Error", OVERLOADED),
	])));
	let server = tokio::spawn(serve_counting(listener, script, Arc::clone(&asks)));
	let env = scripted_env(&base);
	// No caps: the first attempt spends one turn and dies on the server error, the second
	// answers on its first turn. What the two spent together is what the task spent.
	let record_id = 93_700;
	register_subagent_record(SubagentRecord {
		id: record_id,
		role: "polecat".to_string(),
		model: "cheap".to_string(),
		prompt: "spend across two attempts".to_string(),
		status: "running".to_string(),
		..Default::default()
	});
	let budget = Arc::new(SharedBudget::default());
	let carry = Arc::new(RetryCarry::default());
	let agent = retry_agent(
		&env,
		Arc::clone(&budget),
		SubagentRunLimits {
			max_turns: 120,
			max_tokens: None,
			max_cost_usd: None,
		},
		Some(record_steps(record_id)),
		Arc::clone(&carry),
	);
	let (_cancel_tx, cancel_rx) = watch::channel(false);

	carry.arm();
	let outcome = prompt_with_retries(
		&agent,
		"probe, then say what you saw".to_string(),
		cancel_rx,
		record_id,
		env.reply_limit(),
	)
	.await;
	carry.disarm();
	server.abort();

	let Ok(answer) = outcome else {
		panic!("an answer after one retry, not {outcome:?}");
	};
	assert_eq!(answer, "done");
	let record = get_subagent_record(record_id).expect("the worker's record");
	assert_eq!(
		record.tokens_used, 200,
		"the record's tokens are what both attempts read and wrote"
	);
	assert!(
		(record.cost_usd - 0.04).abs() < 1e-9,
		"the record's dollars are the sum of both attempts, got {}",
		record.cost_usd
	);
	assert_eq!(
		record.turns_used, 2,
		"the status read counts the task's turns, both attempts together"
	);
	assert!(
		(budget.session_cost_usd() - 0.04).abs() < 1e-9,
		"the session's dollars are the sum too, got {}",
		budget.session_cost_usd()
	);
	assert_eq!(budget.session_tokens(), 200, "the session's tokens as well");
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.retain(|r| r.id != record_id);
	}
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to shared globals across in-memory futures"
)]
async fn a_cancelled_retry_leaves_the_counters_as_they_were() {
	let _guard = COUNTER_TEST_LOCK
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	let (base, listener, asks) = scripted().await;
	let script = Arc::new(std::sync::Mutex::new(VecDeque::from(vec![
		reply("200 OK", TOOL_TURN),
		reply("500 Internal Server Error", OVERLOADED),
	])));
	let server = tokio::spawn(serve_counting(listener, script, Arc::clone(&asks)));
	let env = scripted_env(&base);
	// The cancel lands during the backoff after the first attempt died on the server error.
	let record_id = 93_701;
	register_subagent_record(SubagentRecord {
		id: record_id,
		role: "polecat".to_string(),
		model: "cheap".to_string(),
		prompt: "cancel during a retry".to_string(),
		status: "running".to_string(),
		..Default::default()
	});
	let budget = Arc::new(SharedBudget::default());
	let carry = Arc::new(RetryCarry::default());
	let agent = retry_agent(
		&env,
		Arc::clone(&budget),
		SubagentRunLimits {
			max_turns: 120,
			max_tokens: None,
			max_cost_usd: None,
		},
		Some(record_steps(record_id)),
		Arc::clone(&carry),
	);
	let (cancel_tx, cancel_rx) = watch::channel(false);
	let watcher = tokio::spawn(async move {
		while asks.load(SeqCst) < 2 {
			tokio::time::sleep(Duration::from_millis(10)).await;
		}
		// The failed attempt has settled and its spend is kept; the next one is on its backoff.
		tokio::time::sleep(Duration::from_millis(250)).await;
		let _ = cancel_tx.send(true);
	});

	carry.arm();
	let outcome = prompt_with_retries(
		&agent,
		"probe, then never mind".to_string(),
		cancel_rx,
		record_id,
		env.reply_limit(),
	)
	.await;
	carry.disarm();
	let _ = watcher.await;
	server.abort();

	assert!(
		matches!(outcome, Err(WorkerFailure::Cancelled)),
		"a cancelled retry ends cancelled, not {outcome:?}"
	);
	let record = get_subagent_record(record_id).expect("the worker's record");
	assert_eq!(
		record.tokens_used, 110,
		"the cancelled attempt added nothing to what the finished one spent"
	);
	assert!(
		(record.cost_usd - 0.02).abs() < 1e-9,
		"the cancelled attempt spent nothing on the record, got {}",
		record.cost_usd
	);
	assert_eq!(record.turns_used, 1, "the task's turns are as they were");
	if let Ok(mut records) = SUBAGENT_RECORDS.write() {
		records.retain(|r| r.id != record_id);
	}
}
