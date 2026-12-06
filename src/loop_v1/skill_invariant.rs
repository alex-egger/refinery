//! Skill/tool exposure invariant: a method may only name tools its reader can actually call.
//!
//! The eleven built-in methods are hand-written Markdown that names tools, exactly like
//! `src/system.md`, and they ship into three readers: the specialist whose preamble carries the
//! method, a root session that runs `skill load`, and any role a task names the skill for.
//! Nothing kept the methods in step with the packs, so `cyber-review` could tell a `research`
//! worker to call `dns_lookup` and `shell`, and a `Cheap` root to call `shell`.
//!
//! Two things hold the line. The text stays inside what every Standard-mode root can call, so
//! `skill load` never has to refuse one of the eleven. The readers narrower than the text — a
//! role without the pack, a Mayor without `csv_profile` — are refused instead, by
//! `prepare_subagent_launch` and `skills::check_exposure`.

use std::collections::BTreeSet;

use crate::loop_v1::{
	model::ModelSpec,
	prompt_invariant::{exposed, withheld},
	skills::{self, BUILTINS, INDEX_DESCRIPTION_CHARS, check_exposure, native_tools_named},
	swarm::{OrchestratorMode, specialist_role_for_skill},
	tools::delegate::compile_role_tools,
};

/// A method's named tools, the canonical role whose preamble carries it, and its body.
fn method(name: &str) -> (BTreeSet<&'static str>, &'static str, &'static str) {
	let text = BUILTINS
		.iter()
		.find(|(known, _)| *known == name)
		.map(|(_, text)| *text)
		.unwrap_or_else(|| panic!("`{name}` is not a built-in skill"));
	let file = skills::parse_skill(text)
		.unwrap_or_else(|error| panic!("`{name}` does not parse: {error}"));
	let role = specialist_role_for_skill(name)
		.unwrap_or_else(|| panic!("no specialist carries `{name}`"));
	(native_tools_named(file.body), role, file.body)
}

#[test]
fn only_a_span_that_is_a_tool_name_counts() {
	let named =
		native_tools_named("`csv_profile` reads it, `filter` is a parameter, `shell` runs it");
	assert_eq!(
		named.iter().copied().collect::<Vec<_>>(),
		["csv_profile", "shell"]
	);
}

#[test]
fn every_method_names_only_tools_its_own_role_is_given() {
	for (name, _) in BUILTINS {
		let (named, role, _) = method(name);
		let pack: BTreeSet<&str> = compile_role_tools(role, 1, 4, true)
			.iter()
			.copied()
			.collect();
		let missing: Vec<&str> = named
			.iter()
			.copied()
			.filter(|tool| !pack.contains(tool))
			.collect();
		assert!(
			missing.is_empty(),
			"skills/{name}/SKILL.md tells the `{role}` specialist to call tools its pack withholds: \
			 {missing:?}. Either stop naming them in the method, or add them to the pack in \
			 src/loop_v1/tools/tool_pack.rs."
		);
	}
}

#[test]
fn every_method_names_only_tools_every_standard_root_can_call() {
	for (name, _) in BUILTINS {
		let (named, _, _) = method(name);
		let named: BTreeSet<String> = named.iter().map(|tool| tool.to_string()).collect();
		for model in [
			ModelSpec::Cheap,
			ModelSpec::Hy4,
			ModelSpec::Glm,
			ModelSpec::Kimi,
			ModelSpec::Custom("invariant-probe".to_string()),
		] {
			let missing = withheld(&named, &exposed(OrchestratorMode::Standard, &model));
			assert!(
				missing.is_empty(),
				"a {model:?} root that runs `skill load {name}` is told to call tools it is not \
				 given: {missing:?}. The method is written for one profile and loaded under several."
			);
		}
	}
}

#[test]
fn a_mayor_that_cannot_run_a_method_is_refused_it() {
	let mayor: Vec<String> = exposed(OrchestratorMode::Mayor, &ModelSpec::default())
		.into_iter()
		.collect();
	let (named, _, body) = method("data-analysis");
	assert!(
		named
			.iter()
			.any(|tool| !mayor.iter().any(|given| given == tool)),
		"the Mayor is given every tool `data-analysis` names, so this test would prove nothing"
	);
	let error = check_exposure("data-analysis", body, &mayor)
		.expect_err("the Mayor cannot run the data method")
		.to_string();
	assert!(
		error.contains("names tools this session is not given"),
		"{error}"
	);
}

#[test]
fn every_description_keeps_its_trigger_words_inside_the_index_cut() {
	for (name, text) in BUILTINS {
		let file = skills::parse_skill(text)
			.unwrap_or_else(|error| panic!("`{name}` does not parse: {error}"));
		let head: String = file
			.description
			.chars()
			.take(INDEX_DESCRIPTION_CHARS)
			.collect();
		assert!(
			head.contains("Load for"),
			"the prompt's index cuts `{name}` at {INDEX_DESCRIPTION_CHARS} characters, before the \
			 words a request uses to find it. Shorten the sentence in front of them."
		);
	}
}

#[test]
fn every_method_has_rules_and_a_report() {
	for (name, text) in BUILTINS {
		let body = skills::parse_skill(text)
			.unwrap_or_else(|error| panic!("`{name}` does not parse: {error}"))
			.body;
		for section in ["\n## Rules\n", "\n## Report\n"] {
			assert!(
				body.contains(section),
				"`{name}` has no `{}` section; the eleven are read as one method",
				section.trim()
			);
		}
	}
}

#[test]
fn a_method_leaves_the_escalation_tool_to_its_preamble() {
	for (name, text) in BUILTINS {
		let body = skills::parse_skill(text)
			.unwrap_or_else(|error| panic!("`{name}` does not parse: {error}"))
			.body;
		assert!(
			!body.contains("escalate_blocker"),
			"`{name}` names `escalate_blocker` again; the preamble already tells every \
			 specialist to call it, and the method keeps only the reason to."
		);
	}
}
