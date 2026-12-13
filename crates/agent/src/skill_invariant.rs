//! Skill/tool exposure invariant: a method may only name tools its reader can actually call.
//!
//! The built-in methods are hand-written Markdown that names tools, exactly like
//! `crates/agent/system.md`, and they ship into three readers: the specialist whose preamble carries the
//! method, a root session that runs `skill load`, and any role a task names the skill for.
//! Nothing kept the methods in step with the packs, so `cyber-review` could tell a `research`
//! worker to call `dns_lookup` and `shell`, and a `Cheap` root to call `shell`.
//!
//! Two things hold the line. A method names only tools the specialist that carries it is given,
//! and a method that sends its reader into another method names only tools that reader is given
//! too. Those tools are mostly given to no root, so a root that loads one of these methods is
//! refused instead, by `refinery_skills::check_exposure`, and told which role to delegate to. A task that
//! names a skill for a role without its tools is refused the same way, by
//! `refinery_swarm::delegate::prepare_subagent_launch`, before a worker is started.

use std::collections::BTreeSet;

use crate::prompt_invariant::{exposed, withheld};
use refinery_base::ModelSpec;
use refinery_base::{OrchestratorMode, specialist_role_for_skill, specialists::SKILL_OWNERS};
use refinery_skills::{BUILTINS, INDEX_DESCRIPTION_CHARS, check_exposure, native_tools_named};
use refinery_swarm::delegate::compile_role_tools;

/// A method's named tools, the canonical role whose preamble carries it when one does, and its
/// body.
fn method(name: &str) -> (BTreeSet<&'static str>, Option<&'static str>, &'static str) {
	let text = BUILTINS
		.iter()
		.find(|(known, _)| *known == name)
		.map(|(_, text)| *text)
		.unwrap_or_else(|| panic!("`{name}` is not a built-in skill"));
	let file = refinery_skills::parse_skill(text)
		.unwrap_or_else(|error| panic!("`{name}` does not parse: {error}"));
	let role = specialist_role_for_skill(name);
	(native_tools_named(file.body), role, file.body)
}

#[test]
fn the_role_a_method_is_listed_under_carries_that_name() {
	for (skill, role) in SKILL_OWNERS {
		let text = refinery_skills::builtin(skill)
			.unwrap_or_else(|| panic!("`{skill}` is not a built-in skill"));
		let file = refinery_skills::parse_skill(text)
			.unwrap_or_else(|error| panic!("`{skill}` does not parse: {error}"));
		assert_eq!(
			file.name, *skill,
			"the one list names `{skill}` as the `{role}` role's method, and that method \
			 names itself `{}`",
			file.name
		);
	}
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
		let (named, owner, _) = method(name);
		// A method no specialist carries has no pack of its own: the root ceiling below covers it.
		let Some(role) = owner else {
			continue;
		};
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
			 crates/toolpack/src/tool_pack/."
		);
	}
}

/// The built-in methods a body tells its reader to load, by `skill load`.
fn loaded_by(body: &str) -> Vec<&'static str> {
	BUILTINS
		.iter()
		.filter_map(|(known, _)| {
			let call = format!("skill load {known}");
			body.match_indices(&call)
				.any(|(at, _)| !body[at + call.len()..].starts_with(['-', '_']))
				.then_some(*known)
		})
		.collect()
}

#[test]
fn a_root_that_cannot_run_a_method_is_refused_and_told_the_role() {
	for (name, _) in BUILTINS {
		let (named, owner, body) = method(name);
		let named: BTreeSet<String> = named.iter().map(|tool| tool.to_string()).collect();
		for model in [
			ModelSpec::Cheap,
			ModelSpec::Hy4,
			ModelSpec::Glm,
			ModelSpec::Kimi,
			ModelSpec::Custom("invariant-probe".to_string()),
		] {
			let given: Vec<String> = exposed(OrchestratorMode::Standard, &model)
				.into_iter()
				.collect();
			let given_set: BTreeSet<String> = given.iter().cloned().collect();
			let missing = withheld(&named, &given_set);
			if missing.is_empty() {
				assert!(
					check_exposure(name, body, &given).is_ok(),
					"a {model:?} root is given every tool `{name}` names and is refused it"
				);
				continue;
			}
			let error = check_exposure(name, body, &given)
				.expect_err("a root is not told to call a tool it is not given")
				.to_string();
			assert!(
				error.contains(&format!(
					"skill `{name}` names tools this session is not given: {}.",
					missing.join(", ")
				)),
				"under {model:?}: {error}"
			);
			if let Some(role) = owner {
				assert!(
					error.contains(&format!(
						"Its method belongs to the `{role}` role: delegate the work with \
						 `delegate_task`."
					)),
					"under {model:?}: {error}"
				);
			}
		}
	}
}

#[test]
fn a_method_a_specialist_is_sent_into_names_only_tools_the_specialist_is_given() {
	for (name, role) in SKILL_OWNERS {
		let pack: BTreeSet<&str> = compile_role_tools(role, 1, 4, true)
			.iter()
			.copied()
			.collect();
		for other in loaded_by(method(name).2) {
			let (named, _, _) = method(other);
			let missing: Vec<&str> = named
				.iter()
				.copied()
				.filter(|tool| !pack.contains(*tool))
				.collect();
			assert!(
				missing.is_empty(),
				"`{name}` sends the `{role}` specialist into `{other}`, which names tools its \
				 pack withholds: {missing:?}. Either stop loading it in the method, or add them \
				 to the pack in crates/toolpack/src/tool_pack/."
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
		let file = refinery_skills::parse_skill(text)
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
		let body = refinery_skills::parse_skill(text)
			.unwrap_or_else(|error| panic!("`{name}` does not parse: {error}"))
			.body;
		for section in ["\n## Rules\n", "\n## Report\n"] {
			assert!(
				body.contains(section),
				"`{name}` has no `{}` section; the methods are read as one",
				section.trim()
			);
		}
	}
}

#[test]
fn a_method_leaves_the_escalation_tool_to_its_preamble() {
	for (name, text) in BUILTINS {
		let body = refinery_skills::parse_skill(text)
			.unwrap_or_else(|error| panic!("`{name}` does not parse: {error}"))
			.body;
		assert!(
			!body.contains("escalate_blocker"),
			"`{name}` names `escalate_blocker` again; the preamble already tells every \
			 specialist to call it, and the method keeps only the reason to."
		);
	}
}
