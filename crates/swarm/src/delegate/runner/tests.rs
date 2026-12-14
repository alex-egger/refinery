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
