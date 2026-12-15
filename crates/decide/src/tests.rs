//! Tests for the `/decide` job: three leaves played by a fake runner that works on the store
//! through the same `decide` actions a real leaf calls — no model in any of it. The tests
//! reach the installed store, so they take the turn the memory tests take, on a scratch
//! workspace of their own so no report lands in the real tree.

use std::{
	future::Future,
	path::{Path, PathBuf},
	sync::Arc,
};

use super::leaves::{LeafRun, leaf_model};
use super::{LeafRunner, run_job};
use crate::tool::{DecideArgs, decide_in};
use refinery_base::Error;
use refinery_base::ModelSpec;
use refinery_base::SwarmConfig;
use refinery_memory::{Store, TAKEN, install_for_tests, reset_for_tests};
use refinery_tools::workspace::{SwarmTaskContext, with_task_workspace};

#[test]
fn every_leaf_of_a_decision_is_answered_by_the_configured_worker_model() {
	let config = SwarmConfig {
		worker_model: ModelSpec::Custom("acme/worker".to_string()),
		lead_model: ModelSpec::Hy4,
		..SwarmConfig::default()
	};
	assert_eq!(
		leaf_model(&config),
		Some(ModelSpec::Custom("acme/worker".to_string()))
	);
}

/// The question the fake leaves work on.
const QUESTION: &str = "Build the fixture, or buy one?";
const SLUG: &str = "build-the-fixture-or-buy-one";

/// What one leaf does when it runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
	/// Does the leaf's own work on the store, through the same actions a real leaf calls.
	Works,
	/// Answers with words and touches nothing: the store stays as it was.
	Words,
	/// Fails with one sentence.
	Fails,
}

/// The runner the tests put in the real one's place, as the wargame's machine does with its
/// sides.
struct Fake {
	store: Arc<Store>,
	draft: Mode,
	challenge: Mode,
	score: Mode,
}

impl LeafRunner for Fake {
	async fn run_leaf(&self, run: LeafRun) -> Result<String, Error> {
		let mode = match run.label.as_ref() {
			"decide-draft" => self.draft,
			"decide-challenge" => self.challenge,
			"decide-score" => self.score,
			other => return Err(format!("no leaf named {other}").into()),
		};
		match mode {
			Mode::Words => Ok("words without work".to_string()),
			Mode::Fails => Err("the model never answered".into()),
			Mode::Works => {
				match run.label.as_ref() {
					"decide-draft" => {
						self.do_(DecideArgs {
							action: "open".to_string(),
							question: Some(QUESTION.to_string()),
							options: Some(vec![
								"build it".to_string(),
								"buy one".to_string(),
								"wait it out".to_string(),
							]),
							..Default::default()
						})
						.await;
						for (name, weight) in [("cost", 3.0), ("fit", 1.0)] {
							self.do_(DecideArgs {
								action: "criterion".to_string(),
								name: Some(name.to_string()),
								weight: Some(weight),
								..Default::default()
							})
							.await;
						}
					}
					"decide-challenge" => {
						self.do_(DecideArgs {
							action: "risk".to_string(),
							text: Some(
								"the bought fixture drifts from the format".to_string(),
							),
							likelihood: Some("medium".to_string()),
							impact: Some("a silent wrong answer".to_string()),
							mitigation: Some(
								"one replay a week against a kept sample".to_string(),
							),
							..Default::default()
						})
						.await;
						self.do_(DecideArgs {
							action: "decision_point".to_string(),
							trigger: Some(
								"the sample set passes a thousand files".to_string(),
							),
							options: Some(vec!["reopen with the vendor".to_string()]),
							watch: Some(true),
							..Default::default()
						})
						.await;
					}
					_ => {
						// The score leaf scored two options whole and left "wait it out"
						// without a score, so the answer names an unscored option.
						for (option, criterion, score, reason) in [
							("build it", "cost", 4, "half a day, and it stays ours"),
							("build it", "fit", 4, "we know the odd corners"),
							("buy one", "cost", 3, "a licence a seat, paid once"),
						] {
							self.do_(DecideArgs {
								action: "score".to_string(),
								option: Some(option.to_string()),
								criterion: Some(criterion.to_string()),
								score: Some(score),
								reason: Some(reason.to_string()),
								..Default::default()
							})
							.await;
						}
					}
				}
				Ok("the leaf did its work".to_string())
			}
		}
	}
}

impl Fake {
	/// One decide action on the installed store, through the tool's own path.
	async fn do_(&self, args: DecideArgs) -> String {
		decide_in(&args, Some(Arc::clone(&self.store)))
			.await
			.unwrap_or_else(|error| panic!("{} failed: {error}", args.action))
	}
}

/// A scratch workspace of the test's own, so a report never lands in the real tree.
struct Scratch(PathBuf);

impl Scratch {
	fn new(tag: &str) -> Self {
		let path =
			std::env::temp_dir().join(format!("refinery-decide-{tag}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&path);
		std::fs::create_dir_all(&path).unwrap();
		// Through the crate's own canonicaliser, which leaves Windows' verbatim prefix out.
		Self(refinery_base::paths::canonicalize(&path).unwrap())
	}

	fn path(&self) -> &Path {
		&self.0
	}
}

impl Drop for Scratch {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.0);
	}
}

/// The work runs with the scratch directory as its workspace.
async fn in_workspace<R>(scratch: &Scratch, work: impl Future<Output = R>) -> R {
	let mut context = SwarmTaskContext::new_root(1, 4);
	context.root = scratch.path().to_path_buf();
	with_task_workspace(context, work).await
}

/// A store of the test's own, installed as the run's file.
async fn installed() -> Arc<Store> {
	let pool = sqlx::sqlite::SqlitePoolOptions::new()
		.max_connections(1)
		.connect("sqlite::memory:")
		.await
		.unwrap();
	refinery_memory::MIGRATOR.run(&pool).await.unwrap();
	let store = Arc::new(Store::on(pool, "/work/app"));
	install_for_tests(Arc::clone(&store));
	store
}

#[tokio::test]
async fn a_decision_run_opens_challenges_scores_and_writes_the_report() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	let scratch = Scratch::new("full");
	let store = installed().await;
	let fake = Fake {
		store: Arc::clone(&store),
		draft: Mode::Works,
		challenge: Mode::Works,
		score: Mode::Works,
	};
	let out = in_workspace(&scratch, run_job(QUESTION, &fake))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let path = scratch.path().join("decisions").join(format!("{SLUG}.md"));
	assert!(
		out.contains(&format!("{} written", path.display())),
		"the answer names the path:\n{out}"
	);
	assert!(
		out.contains("1. build it 4.00 of 5.00"),
		"the ranking:\n{out}"
	);
	assert!(out.contains("2. buy one 2.25 of 5.00"), "{out}");
	// The score leaf left "wait it out" without a score: it is named, never a zero.
	assert!(out.contains("· wait it out · unscored"), "{out}");
	// The challenge's watch is named for the decision, and it is here.
	assert!(
		store
			.watch_named(&format!("decide-{SLUG}"))
			.await
			.unwrap()
			.is_some(),
		"the decision point became a watch"
	);
	// The report holds what the plan asks of it, sections in order.
	let written = std::fs::read_to_string(&path).unwrap();
	for section in [
		"# Decision: Build the fixture, or buy one?",
		"## The options, by weighted total",
		"1. build it — 4.00 of 5.00",
		"## The matrix",
		"## The scores, each with its reason",
		"## The register",
		"## The points, and their watches",
		"watch decide-build-the-fixture-or-buy-one",
		"A pair nobody scored is left out of the totals, never read as a zero.",
		"A score is an argument written down with its reason, and not a measurement.",
	] {
		assert!(
			written.contains(section),
			"missing {section:?} in:\n{written}"
		);
	}
	assert!(!written.contains("What failed on the way"), "{written}");
	reset_for_tests();
}

#[tokio::test]
async fn a_draft_that_fails_fails_the_job_with_one_sentence() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	let scratch = Scratch::new("draft-fails");
	let store = installed().await;
	let fake = Fake {
		store: Arc::clone(&store),
		draft: Mode::Fails,
		challenge: Mode::Works,
		score: Mode::Works,
	};
	let failed = in_workspace(&scratch, run_job(QUESTION, &fake))
		.await
		.expect_err("the draft failed");
	assert_eq!(
		failed.to_string(),
		"the draft leaf failed: the model never answered",
		"one sentence, and nothing more: {failed}"
	);
	assert!(
		!scratch.path().join("decisions").exists(),
		"no report is written without a draft"
	);
	reset_for_tests();
}

#[tokio::test]
async fn a_draft_that_opens_nothing_fails_the_job_with_one_sentence() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	let scratch = Scratch::new("draft-words");
	let store = installed().await;
	let fake = Fake {
		store: Arc::clone(&store),
		draft: Mode::Words,
		challenge: Mode::Words,
		score: Mode::Words,
	};
	let failed = in_workspace(&scratch, run_job(QUESTION, &fake))
		.await
		.expect_err("nothing was opened");
	assert!(
		failed
			.to_string()
			.contains("the draft leaf opened no decision for"),
		"{failed}"
	);
	reset_for_tests();
}

#[tokio::test]
async fn a_leaf_that_fails_is_named_and_the_rest_goes_on() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	let scratch = Scratch::new("challenge-fails");
	let store = installed().await;
	let fake = Fake {
		store: Arc::clone(&store),
		draft: Mode::Works,
		challenge: Mode::Fails,
		score: Mode::Works,
	};
	let out = in_workspace(&scratch, run_job(QUESTION, &fake))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.contains("the challenge leaf failed: the model never answered"),
		"the failure is named in the answer:\n{out}"
	);
	assert!(out.contains("1. build it 4.00 of 5.00"), "{out}");
	let path = scratch.path().join("decisions").join(format!("{SLUG}.md"));
	let written = std::fs::read_to_string(&path).unwrap();
	assert!(
		written.contains("## What failed on the way")
			&& written.contains("the challenge leaf failed: the model never answered"),
		"{written}"
	);
	reset_for_tests();
}

#[tokio::test]
async fn without_the_file_open_the_job_says_so() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();
	let scratch = Scratch::new("no-store");
	let fake = Fake {
		store: Arc::new(Store::on(
			sqlx::sqlite::SqlitePoolOptions::new()
				.max_connections(1)
				.connect("sqlite::memory:")
				.await
				.unwrap(),
			"/work/app",
		)),
		draft: Mode::Works,
		challenge: Mode::Words,
		score: Mode::Words,
	};
	let failed = in_workspace(&scratch, run_job(QUESTION, &fake))
		.await
		.expect_err("no file is open");
	assert!(
		failed
			.to_string()
			.contains("decide weighs its decisions in the memory file, and none is open"),
		"{failed}"
	);
	reset_for_tests();
}
