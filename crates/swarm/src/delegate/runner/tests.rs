use std::{
	sync::{
		Arc,
		atomic::{AtomicUsize, Ordering::SeqCst},
	},
	time::Duration,
};

use rig::AgentBuilder;
use tokio::sync::watch;

use super::*;
use crate::delegate::COUNTER_TEST_LOCK;
use refinery_base::dotenv::Env;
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
