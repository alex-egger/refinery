//! The briefs and the five runs, on a fake runner: no test here ever reaches a model.

use std::sync::{
	Arc, Mutex,
	atomic::{AtomicUsize, Ordering},
};

use super::{
	job::{
		LeafModel, LeafOutcome, LeafRun, LeafRunner, RedteamOutcome, brief_model, run_redteam,
	},
	stance::{LEAF_TOOLS, REDTEAM_RULES, STANCES, leaf_brief, synthesis_brief},
	target::Target,
};
use refinery_base::ModelSpec;
use refinery_base::SwarmConfig;

fn text_target() -> Target {
	Target::Text {
		name: "the drone plan".to_string(),
		slug: "the-drone-plan".to_string(),
		body: "two lines\nof text".to_string(),
	}
}

fn ok(body: &str, cost: f64) -> LeafOutcome {
	LeafOutcome {
		body: Ok(body.to_string()),
		cost_usd: cost,
	}
}

fn err(error: &str, cost: f64) -> LeafOutcome {
	LeafOutcome {
		body: Err(error.into()),
		cost_usd: cost,
	}
}

/// The fake in the seam's place: one answer per call, in the order the job asks, and what each
/// call was asked to run on.
#[derive(Clone)]
struct FakeLeaves(Arc<FakeShared>);

struct FakeShared {
	answers: Vec<LeafOutcome>,
	next: AtomicUsize,
	asked: Mutex<Vec<(String, LeafModel)>>,
}

impl LeafRunner for FakeLeaves {
	async fn run_leaf(&self, run: LeafRun) -> LeafOutcome {
		self.0
			.asked
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.push((run.label.to_string(), run.model));
		let at = self.0.next.fetch_add(1, Ordering::SeqCst);
		self.0
			.answers
			.get(at)
			.cloned()
			.unwrap_or_else(|| LeafOutcome {
				body: Ok("a run past the end of the script".to_string()),
				cost_usd: 0.0,
			})
	}
}

fn leaves(answers: Vec<LeafOutcome>) -> FakeLeaves {
	FakeLeaves(Arc::new(FakeShared {
		answers,
		next: AtomicUsize::new(0),
		asked: Mutex::new(Vec::new()),
	}))
}

const SYNTHESIS_BODY: &str = "\
## The critiques, ranked

### 1. The rollout assumes a key that no one holds
- the assumptions (`redteam-assumptions`).

### 2. One supplier feeds every line
- the adversary (`redteam-adversary`).

## What to change first
- name the key's owner.

## Sources
- the plan itself.";

#[tokio::test]
async fn a_failed_leaf_is_named_and_the_synthesis_goes_on_the_rest() {
	let target = text_target();
	let outcome = run_redteam(
		&target,
		leaves(vec![
			ok("### the adversary argued.", 0.25),
			err("subagent execution failed: provider refused", 0.125),
			ok("### the effects argued.", 0.25),
			ok("### the steelman argued.", 0.25),
			ok(SYNTHESIS_BODY, 0.25),
		]),
	)
	.await
	.expect("three critiques still rank");

	assert!(
		outcome.markdown.contains(
			"- the assumptions (`redteam-assumptions`): subagent execution failed: provider refused"
		),
		"{}",
		outcome.markdown
	);
	assert!(
		outcome
			.markdown
			.contains("The target is the text as it was given:\n\n> two lines\n> of text"),
		"the target paragraph opens the report"
	);
	assert_eq!(
		outcome.output,
		"report: redteam/the-drone-plan.md\n\
		 1. The rollout assumes a key that no one holds\n\
		 2. One supplier feeds every line"
	);
}

#[tokio::test]
async fn fewer_than_three_critiques_fail_the_job_with_what_was_spent() {
	let target = text_target();
	let error = run_redteam(
		&target,
		leaves(vec![
			ok("### the adversary argued.", 0.25),
			err("subagent execution failed: provider refused", 0.125),
			err("the run was cancelled", 0.125),
			err("subagent execution failed: quota", 0.25),
		]),
	)
	.await
	.expect_err("one critique does not rank");
	assert_eq!(error.to_string().lines().count(), 1, "{error}");
	assert!(
		error.to_string()
			== "the red team of \"the drone plan\" stopped: 1 of the four leaves finished, and \
			    $0.75 of the four leaves' $4.00 cap was spent",
		"{error}"
	);
}

#[tokio::test]
async fn a_synthesis_that_fails_fails_the_job_with_what_was_spent() {
	let target = text_target();
	let error = run_redteam(
		&target,
		leaves(vec![
			ok("### a.", 0.25),
			ok("### b.", 0.25),
			ok("### c.", 0.25),
			ok("### d.", 0.25),
			err("subagent execution failed: provider refused\nagain", 0.25),
		]),
	)
	.await
	.expect_err("no synthesis, no report");
	assert_eq!(error.to_string().lines().count(), 1, "{error}");
	assert!(
		error
			.to_string()
			.contains("stopped at the synthesis: subagent execution failed: provider refused")
			&& error.to_string().ends_with("$1.25 was spent"),
		"{error}"
	);
}

#[tokio::test]
async fn every_redteam_outcome_carries_the_whole_report_once() {
	let target = text_target();
	let outcome: RedteamOutcome = run_redteam(
		&target,
		leaves(vec![
			ok("### a.", 0.0),
			ok("### b.", 0.0),
			ok("### c.", 0.0),
			ok("### d.", 0.0),
			ok(SYNTHESIS_BODY, 0.0),
		]),
	)
	.await
	.expect("four critiques rank");
	assert!(outcome.markdown.starts_with("# Red team: the drone plan\n"));
	assert!(
		outcome
			.markdown
			.ends_with("A critique is an argument, not a finding.\n")
	);
	assert!(
		outcome
			.output
			.starts_with("report: redteam/the-drone-plan.md\n")
	);
}

#[test]
fn a_leaf_brief_names_its_stance_the_rules_the_method_and_the_reading_tools() {
	let target = text_target();
	for stance in &STANCES {
		let brief = leaf_brief(stance, &target);
		assert_eq!(brief.label.as_ref(), stance.label);
		assert!(
			brief
				.instructions
				.starts_with(&format!("You are {} of a red team", stance.name)),
			"{}",
			brief.instructions
		);
		assert!(
			brief
				.instructions
				.contains("no real person named as a target"),
			"the rules ride with every stance"
		);
		assert!(
			brief.instructions.contains("# Method\n")
				&& brief.instructions.contains("## The adversary"),
			"the method is embedded as a specialist's method is"
		);
		assert!(
			brief.prompt.contains("> two lines"),
			"the target is handed in the prompt"
		);
		assert!(brief.prompt.contains("[S#]"), "the ask names its sources");
	}
}

#[test]
fn the_leaves_run_on_the_reading_tools_only() {
	let expected: [&str; 15] = [
		"read_directory",
		"read_file",
		"file_outline",
		"code_context",
		"grep",
		"pdf_read",
		"csv_profile",
		"xlsx_read",
		"source_search",
		"source_open",
		"library_search",
		"web_search",
		"web_fetch",
		"docs_search",
		"attack_lookup",
	];
	assert_eq!(LEAF_TOOLS, expected);
	for name in LEAF_TOOLS {
		for writes in [
			"write", "edit", "append", "delete", "shell", "patch", "refactor",
		] {
			assert!(!name.contains(writes), "{name} must not write anything");
		}
	}
}

#[test]
fn the_synthesis_brief_hands_it_the_target_the_critiques_and_the_gaps() {
	let target = text_target();
	let critiques = STANCES
		.iter()
		.map(|stance| super::stance::Critique {
			name: stance.name,
			label: stance.label,
			body: format!("### {name} argued.", name = stance.name),
		})
		.collect::<Vec<_>>();
	let failed = vec![super::stance::FailedLeaf {
		name: STANCES[3].name,
		label: STANCES[3].label,
		error: "the run was cancelled".to_string(),
	}];
	let brief = synthesis_brief(&target, &critiques, &failed);
	assert_eq!(brief.label.as_ref(), "redteam-synthesis");
	assert!(
		brief.tools.is_empty(),
		"the synthesis needs no tools: it ranks what it was handed"
	);
	for section in [
		"## The critiques, ranked",
		"## What to change first",
		"## Sources",
		"### <rank>. <its claim in one line>",
	] {
		assert!(brief.instructions.contains(section), "missing: {section}");
	}
	for stance in STANCES.iter().take(3) {
		assert!(
			brief.prompt.contains(&format!(
				"## {name} (`{label}`)",
				name = stance.name,
				label = stance.label
			)),
			"{}",
			brief.prompt
		);
	}
	assert!(
		brief
			.prompt
			.contains("the steelman (`redteam-steelman`) did not finish, so no critique of that stance exists: the run was cancelled"),
		"{}",
		brief.prompt
	);
	assert!(brief.prompt.contains("> two lines"));
	assert!(
		brief
			.prompt
			.contains("The title and the last line of the report are written for you.")
	);
}

#[tokio::test]
async fn the_stances_argue_on_the_worker_model_and_the_synthesis_ranks_on_the_lead() {
	let target = text_target();
	let runner = leaves(vec![
		ok("### a.", 0.0),
		ok("### b.", 0.0),
		ok("### c.", 0.0),
		ok("### d.", 0.0),
		ok(SYNTHESIS_BODY, 0.0),
	]);
	run_redteam(&target, runner.clone())
		.await
		.expect("four critiques rank");
	let asked = runner
		.0
		.asked
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.clone();
	assert_eq!(asked.len(), 5, "{asked:?}");
	// The four stances run at once, so their order is the scheduler's; each is a stance.
	let mut stances: Vec<&str> = asked[..4].iter().map(|(label, _)| label.as_str()).collect();
	stances.sort_unstable();
	assert_eq!(
		stances,
		[
			"redteam-adversary",
			"redteam-assumptions",
			"redteam-effects",
			"redteam-steelman"
		]
	);
	for (label, model) in &asked[..4] {
		assert_eq!(*model, LeafModel::Worker, "{label}");
	}
	// The synthesis is asked for once, after the stances, and it ranks on the lead.
	assert_eq!(asked[4], ("redteam-synthesis".to_string(), LeafModel::Lead));
}

#[test]
fn a_stance_is_answered_by_the_configured_worker_model_and_the_synthesis_by_the_lead() {
	let config = SwarmConfig {
		worker_model: ModelSpec::Custom("acme/worker".to_string()),
		lead_model: ModelSpec::Hy4,
		..SwarmConfig::default()
	};
	assert_eq!(
		brief_model(LeafModel::Worker, &config),
		Some(ModelSpec::Custom("acme/worker".to_string()))
	);
	// No model named is the briefed run's lead model, whatever the lead is.
	assert_eq!(brief_model(LeafModel::Lead, &config), None);
}

#[test]
fn the_rules_block_says_what_a_critique_may_not_do() {
	for line in [
		"no working exploit",
		"no instructions for attacking a real system",
		"no plan of an operation against a real target",
		"no real person named as a target",
		"A critique of a defense names the fix",
		"Public sources only, cited",
	] {
		assert!(REDTEAM_RULES.contains(line), "missing: {line}");
	}
}
