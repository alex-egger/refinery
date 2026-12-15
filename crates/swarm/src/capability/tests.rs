//! Tests for the pre-dispatch capability gate.

use std::sync::{
	Arc,
	atomic::{AtomicUsize, Ordering},
};

use super::*;
use crate::delegate::COUNTER_TEST_LOCK;

fn test_env() -> Env {
	Env::from_toml_str("personal = \"sk-test\"\nor_url = \"https://example.test/v1\"")
		.expect("minimal env")
}

/// A prober that answers from a script instead of a provider.
struct ScriptedProber {
	filed: bool,
	wrote: &'static str,
	fails: bool,
	calls: AtomicUsize,
}

impl CapabilityProber for ScriptedProber {
	fn probe<'a>(&'a self, _model: &'a ModelSpec, _env: &'a Env) -> ProbeFuture<'a> {
		self.calls.fetch_add(1, Ordering::SeqCst);
		let (filed, wrote, fails) = (self.filed, self.wrote, self.fails);
		Box::pin(async move {
			if fails {
				return Err("the provider refused the probe".into());
			}
			Ok(ProbeReport {
				filed,
				wrote: wrote.to_string(),
			})
		})
	}
}

fn scripted(filed: bool, wrote: &'static str) -> Arc<ScriptedProber> {
	Arc::new(ScriptedProber {
		filed,
		wrote,
		fails: false,
		calls: AtomicUsize::new(0),
	})
}

#[test]
fn the_tool_files_one_non_empty_answer_and_refuses_the_rest() {
	let slot = ProbeSlot::new();
	let error = report_capability_in(
		&slot,
		&ReportCapabilityArgs {
			answer: "   ".into(),
		},
	)
	.expect_err("an empty answer is not an answer");
	assert!(error.to_string().contains("needs an answer"), "{error}");
	assert!(slot.take().is_none());

	let filed = report_capability_in(
		&slot,
		&ReportCapabilityArgs {
			answer: "yes".into(),
		},
	)
	.expect("the first answer is filed");
	assert!(filed.contains(FINAL_MARKER), "{filed}");
	assert_eq!(slot.take().as_deref(), Some("yes"));

	let slot = ProbeSlot::new();
	report_capability_in(
		&slot,
		&ReportCapabilityArgs {
			answer: "yes".into(),
		},
	)
	.expect("first");
	let error = report_capability_in(
		&slot,
		&ReportCapabilityArgs {
			answer: "yes".into(),
		},
	)
	.expect_err("one answer a probe");
	assert!(error.to_string().contains("already filed"), "{error}");
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_model_that_files_nothing_refuses_the_wave_and_names_what_it_wrote() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	set_test_prober(scripted(false, "I would be happy to help."));

	let error = ensure_models_call_tools(&[ModelSpec::Glm], &test_env())
		.await
		.expect_err("a silent model must refuse the wave");
	assert!(
		error.to_string().contains("the wave cannot be dispatched"),
		"{error}"
	);
	assert!(
		error.to_string().contains("filed no capability answer"),
		"{error}"
	);
	assert!(
		error.to_string().contains("I would be happy to help."),
		"{error}"
	);

	set_test_prober(Arc::new(AlwaysFiledProber));
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_proven_model_is_asked_once_per_process() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	let prober = scripted(true, "");
	set_test_prober(prober.clone());

	ensure_models_call_tools(&[ModelSpec::Glm], &test_env())
		.await
		.expect("a model that files is proven");
	ensure_models_call_tools(&[ModelSpec::Glm], &test_env())
		.await
		.expect("a proven model stays proven");
	assert_eq!(
		prober.calls.load(Ordering::SeqCst),
		1,
		"a proven model must not be probed again"
	);

	set_test_prober(Arc::new(AlwaysFiledProber));
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_probe_that_cannot_run_refuses_rather_than_dispatching() {
	let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
	set_test_prober(Arc::new(ScriptedProber {
		filed: false,
		wrote: "",
		fails: true,
		calls: AtomicUsize::new(0),
	}));

	let error = ensure_models_call_tools(&[ModelSpec::Glm], &test_env())
		.await
		.expect_err("a model that cannot be probed must refuse the wave");
	assert!(error.to_string().contains("could not be probed"), "{error}");

	set_test_prober(Arc::new(AlwaysFiledProber));
}
