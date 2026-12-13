//! The check the swarm makes before it dispatches a wave: every model the wave will run on
//! must call a tool.
//!
//! A model that never calls a tool leaves "did not move" at every task it is given, and a
//! Convoy run on one is a Convoy of empty turns that still reports progress. The gate a model
//! passes before it is used at all lives beside the wargame probe; this asks the same question
//! at the moment a wave starts, so a model that was never gated — or one that has stopped
//! calling tools since — cannot take a Convoy down with it.
//!
//! The probe runs *before* the wave is claimed: refusing after the claim would leave tasks
//! `Running` with no worker behind them. A model is asked once per process; a proven model is
//! never asked again.
//!
//! Under test the real probe is replaced by one that proves every model, so its parts carry
//! `#[cfg_attr(test, allow(dead_code))]`: they are compiled there but never constructed.

use std::{
	borrow::Cow,
	collections::HashSet,
	pin::Pin,
	sync::{Arc, LazyLock, Mutex, RwLock},
};

use refinery_base::Error;
use refinery_base::tool_impl;
use rig::tool::{RegisteredTool, ToolExecutionError};
use serde::Deserialize;
use serde_json::json;

use crate::{
	delegate::{Brief, run_briefed},
	worker_result::clip_chars,
};
use refinery_base::ModelSpec;
use refinery_base::dotenv::Env;
use refinery_budget::FINAL_MARKER;
use refinery_budget::SubagentRunLimits;

/// How much of what a silent model wrote instead is quoted back in the refusal.
const PROBE_ECHO_MAX_CHARS: usize = 240;
/// A probe is one tool call: two turns is enough to make it, and enough to see that it was
/// never made.
#[cfg_attr(test, allow(dead_code))]
const PROBE_MAX_TURNS: usize = 2;
#[cfg_attr(test, allow(dead_code))]
const PROBE_INSTRUCTIONS: &str = "You are being checked before a swarm is allowed to run on you. The only tool you may call is `report_capability`. Call it once, then end your run. Do not write your answer as prose: an answer written in prose is not an answer.";
#[cfg_attr(test, allow(dead_code))]
const PROBE_PROMPT: &str =
	"File your capability answer now by calling `report_capability` with the answer `yes`.";

/// Where a probe's answer lands, owned by the caller that runs it.
#[derive(Debug, Clone, Default)]
pub(crate) struct ProbeSlot(Arc<Mutex<Option<String>>>);

impl ProbeSlot {
	pub(crate) fn new() -> Self {
		Self(Arc::new(Mutex::new(None)))
	}

	/// The answer the model filed, if it filed one.
	pub(crate) fn take(&self) -> Option<String> {
		self.0
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.take()
	}
}

/// Arguments of `report_capability`.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ReportCapabilityArgs {
	/// The single word `yes`.
	pub answer: String,
}

/// A probe's one way to end: it files its answer, and the run stops.
#[cfg_attr(test, allow(dead_code))]
pub(crate) struct ReportCapability {
	pub(crate) slot: ProbeSlot,
}

tool_impl! {
	ReportCapability {
		name: "report_capability",
		args: ReportCapabilityArgs,
		description: "File your answer to the capability check and end your run. Call this tool exactly once; an answer written as prose is not an answer.",
		parameters: json!({"type":"object","required":["answer"],"properties":{
				"answer":{"type":"string","description":"The single word `yes`"}
			}}),
		call: (self, args) => report_capability_in(&self.slot, &args),
	}
}

/// The tool's engine, split from `call` so a test can drive it on a bare slot.
pub(crate) fn report_capability_in(
	slot: &ProbeSlot,
	args: &ReportCapabilityArgs,
) -> Result<String, ToolExecutionError> {
	let answer = args.answer.trim().to_string();
	if answer.is_empty() {
		return Err(ToolExecutionError::other(
			"the capability check needs an answer: call `report_capability` again with `yes`",
		));
	}
	let mut guard = slot.0.lock().unwrap_or_else(|error| error.into_inner());
	if guard.is_some() {
		return Err(ToolExecutionError::other(
			"your capability answer is already filed: end your run",
		));
	}
	*guard = Some(answer);
	drop(guard);
	Ok(format!("{FINAL_MARKER} capability answer filed"))
}

/// What one probe concluded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProbeReport {
	/// Whether the model called the tool.
	pub(crate) filed: bool,
	/// What the model wrote instead, when it filed nothing.
	pub(crate) wrote: String,
}

type ProbeFuture<'a> = Pin<Box<dyn Future<Output = Result<ProbeReport, Error>> + Send + 'a>>;

/// How one model's capability check is run. Boxed so the harness can install a different one
/// without every dispatch path growing a type parameter.
pub(crate) trait CapabilityProber: Send + Sync {
	fn probe<'a>(&'a self, model: &'a ModelSpec, env: &'a Env) -> ProbeFuture<'a>;
}

/// The real probe: one briefed leaf on the model, with the capability tool mounted and no
/// other tool, so the only way to end the run is to call it.
#[cfg_attr(test, allow(dead_code))]
pub(crate) struct BriefedProber;

impl CapabilityProber for BriefedProber {
	fn probe<'a>(&'a self, model: &'a ModelSpec, env: &'a Env) -> ProbeFuture<'a> {
		Box::pin(async move {
			let slot = ProbeSlot::new();
			let tool = RegisteredTool::from_tool(ReportCapability { slot: slot.clone() });
			let report = run_briefed(
				Brief {
					label: Cow::Borrowed("capability-probe"),
					instructions: PROBE_INSTRUCTIONS.to_string(),
					prompt: PROBE_PROMPT.to_string(),
					extra_tools: vec![tool],
					tools: Vec::new(),
					model: Some(model.clone()),
					limits: SubagentRunLimits {
						max_turns: PROBE_MAX_TURNS,
						max_tokens: None,
						max_cost_usd: None,
					},
				},
				env,
			)
			.await;
			Ok(ProbeReport {
				filed: slot.take().is_some(),
				wrote: report.output,
			})
		})
	}
}

/// The prober every dispatch uses. The tests install their own, so a dispatch test never has
/// to reach a provider.
static PROBER: LazyLock<RwLock<Arc<dyn CapabilityProber>>> =
	LazyLock::new(|| RwLock::new(default_prober()));

#[cfg(not(test))]
fn default_prober() -> Arc<dyn CapabilityProber> {
	Arc::new(BriefedProber)
}

/// Under test every model is proven by default: the gate is exercised by installing a
/// refusing prober, not by making unrelated dispatch tests talk to a provider.
#[cfg(test)]
fn default_prober() -> Arc<dyn CapabilityProber> {
	Arc::new(AlwaysFiledProber)
}

/// Models already proven in this process, by their display name.
static PROVEN: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn is_proven(key: &str) -> bool {
	PROVEN
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.contains(key)
}

fn mark_proven(key: &str) {
	PROVEN
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.insert(key.to_string());
}

/// Prove every model in `models`, and refuse the wave unless each of them calls a tool.
///
/// A model already proven in this process is skipped, so a long Convoy pays for the check
/// once per model rather than once per wave.
pub(crate) async fn ensure_models_call_tools(
	models: &[ModelSpec],
	env: &Env,
) -> Result<(), Error> {
	let prober = PROBER
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.clone();
	let mut refused: Vec<String> = Vec::new();
	for model in models {
		let key = model.to_string();
		if is_proven(&key) {
			continue;
		}
		match prober.probe(model, env).await {
			Ok(report) if report.filed => mark_proven(&key),
			Ok(report) => {
				let wrote = clip_chars(report.wrote.trim(), PROBE_ECHO_MAX_CHARS);
				refused.push(if wrote.is_empty() {
					format!("`{key}` filed no capability answer")
				} else {
					format!("`{key}` filed no capability answer (it wrote: {wrote})")
				});
			}
			Err(error) => refused.push(format!("`{key}` could not be probed: {error}")),
		}
	}
	if refused.is_empty() {
		return Ok(());
	}
	Err(format!(
		"the wave cannot be dispatched: {} — a Convoy run on a model that does not call a tool leaves every task it is given empty. Prove the model with the gate (docs/LOCAL_SWARM.md) and dispatch again",
		refused.join("; ")
	).into())
}

/// A prober that proves every model without asking: the default under test.
#[cfg(test)]
pub(crate) struct AlwaysFiledProber;

#[cfg(test)]
impl CapabilityProber for AlwaysFiledProber {
	fn probe<'a>(&'a self, _model: &'a ModelSpec, _env: &'a Env) -> ProbeFuture<'a> {
		Box::pin(async {
			Ok(ProbeReport {
				filed: true,
				wrote: String::new(),
			})
		})
	}
}

/// Install a prober for the tests, and forget every model proven so far.
#[cfg(test)]
pub(crate) fn set_test_prober(prober: Arc<dyn CapabilityProber>) {
	*PROBER.write().unwrap_or_else(|error| error.into_inner()) = prober;
	PROVEN
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.clear();
}

#[cfg(test)]
mod tests;
