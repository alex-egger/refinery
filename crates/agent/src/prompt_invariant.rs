//! Prompt/tool exposure invariant: a prompt may only name tools its reader can actually call.
//!
//! The prompts are hand-written Markdown; the tools a session exposes are computed by
//! [`refinery_toolpack::root_tools`] from the orchestrator mode, the model ceiling and the
//! environment. Nothing kept the two in step, so `crates/agent/system.md` could tell the model to run
//! `cargo_check` and `append_file` while the Standard-mode ceiling withheld both, and every such
//! call came back "withheld by the active role/model tool policy".
//!
//! These tests are the guard. They read the shipped prompts, keep the backticked spans that name
//! a tool the crate actually has, and require each one to be exposed in every configuration that
//! prompt ships with.
//!
//! Scope: a prompt that names a tool which does not exist at all is a different failure and is
//! not caught here, because a backticked span only counts when it matches a known tool name.

use std::collections::BTreeSet;

use crate::{LOCAL_SYSTEM_PROMPT, SYSTEM_PROMPT};
use refinery_base::ModelSpec;
use refinery_base::{OrchestratorMode, SwarmConfig};
use refinery_swarm::MAYOR_SYSTEM_PROMPT;
use refinery_toolpack::{
	MAYOR_NATIVE_TOOL_NAMES, NATIVE_TOOL_COUNT, ROOT_NATIVE_TOOL_NAMES, profiles, root_tools,
};

/// Every hosted model preset that can drive a root session, plus one custom ID.
fn model_specs() -> Vec<ModelSpec> {
	vec![
		ModelSpec::Cheap,
		ModelSpec::Hy4,
		ModelSpec::Glm,
		ModelSpec::Kimi,
		ModelSpec::Custom("invariant-probe".to_string()),
	]
}

/// Every tool name the crate knows: the root registry, the Mayor allowlist, the per-model
/// ceilings, and the swarm-only tool the pack mounts for a worker.
fn known_tool_names() -> BTreeSet<String> {
	let mut names: BTreeSet<String> = ROOT_NATIVE_TOOL_NAMES
		.iter()
		.map(|name| name.to_string())
		.collect();
	names.extend(MAYOR_NATIVE_TOOL_NAMES.iter().map(|name| name.to_string()));
	let mut ceilings = model_specs();
	ceilings.push(ModelSpec::Local);
	for model in &ceilings {
		names.extend(
			profiles::model_tool_ceiling(model)
				.iter()
				.map(|name| name.to_string()),
		);
	}
	names.insert("escalate_blocker".to_string());
	names
}

/// The tool names a prompt names: a backticked span that is exactly a known tool name.
///
/// Prompts also backtick parameter and field names (`compact`, `symbol`, `ranges`, `filter`), so a
/// span counts only when the crate has a tool by that name.
fn tools_named_in(prompt: &str, known: &BTreeSet<String>) -> BTreeSet<String> {
	prompt
		.split('`')
		.skip(1)
		.step_by(2)
		.map(str::trim)
		.filter(|span| known.contains(*span))
		.map(str::to_string)
		.collect()
}

/// The tools a root session exposes, with the environment answered as permissively as it can be:
/// inside a git repository, image engine present, no MCP servers and no Mayor MCP allowlist. That
/// way these tests measure policy drift rather than what this machine happens to have installed.
pub(crate) fn exposed(mode: OrchestratorMode, model: &ModelSpec) -> BTreeSet<String> {
	let swarm = SwarmConfig {
		mayor_mcp_allowlist: Vec::new(),
		..SwarmConfig::default()
	};
	// An explicit `none`, not the empty list that is the legacy expose-all: whatever another test
	// has put on the shared catalog at this moment, no MCP tool reaches these tests.
	let no_mcp = ["none".to_string()];
	root_tools(mode, &swarm, &no_mcp, model, true, true)
		.into_iter()
		.collect()
}

/// The named tools this configuration withholds, for the failure message.
pub(crate) fn withheld<'a>(
	named: &'a BTreeSet<String>,
	exposed: &BTreeSet<String>,
) -> Vec<&'a str> {
	named
		.iter()
		.filter(|name| !exposed.contains(*name))
		.map(String::as_str)
		.collect()
}

/// Tools the Mayor contract names as belonging to someone else. `orchestrator_system_prompt`
/// appends that contract to a mayor session's prompt and it describes the whole swarm: what a
/// Polecat runs in its worktree, what the Refinery runs, what a specialist may reach for. Those
/// mentions are not instructions to the reader, so they are exempt. Anything else the contract
/// names must be a tool the Mayor is actually given.
const MAYOR_CONTRACT_FOREIGN_TOOLS: &[&str] = &[
	"cargo_test",   // the Refinery's per-task acceptance filter
	"cargo_verify", // a Polecat's verification, and the Refinery's
	"shell",        // a specialist's commands, behind the user's approval
];

#[test]
fn default_standard_mode_exposes_every_tool_the_base_prompt_names() {
	let known = known_tool_names();
	let named = tools_named_in(SYSTEM_PROMPT, &known);
	let exposed = exposed(OrchestratorMode::Standard, &ModelSpec::default());
	let missing = withheld(&named, &exposed);
	assert!(
		missing.is_empty(),
		"crates/agent/system.md tells the model to call tools the default Standard mode withholds: \
		 {missing:?}. Either stop naming them in the prompt, or add them to \
		 ROOT_STANDARD_TOOL_NAMES in crates/toolpack/src/root_set.rs."
	);
}

#[test]
fn every_model_ceiling_exposes_every_tool_the_base_prompt_names() {
	let known = known_tool_names();
	let named = tools_named_in(SYSTEM_PROMPT, &known);
	let mut drift = Vec::new();
	for model in model_specs() {
		let exposed = exposed(OrchestratorMode::Standard, &model);
		let missing = withheld(&named, &exposed);
		if !missing.is_empty() {
			drift.push(format!("{model:?}: {missing:?}"));
		}
	}
	assert!(
		drift.is_empty(),
		"crates/agent/system.md names tools that a Standard-mode model ceiling withholds. The prompt is \
		 written for one profile and shipped with several: {drift:?}"
	);
}

#[test]
fn local_prompt_names_only_tools_the_local_ceiling_exposes() {
	let known = known_tool_names();
	let named = tools_named_in(LOCAL_SYSTEM_PROMPT, &known);
	let exposed = exposed(OrchestratorMode::Standard, &ModelSpec::Local);
	let missing = withheld(&named, &exposed);
	assert!(
		missing.is_empty(),
		"crates/agent/local_system.md names tools the model on this machine is not given: {missing:?}"
	);
}

#[test]
fn mayor_contract_instructs_only_tools_the_mayor_is_given() {
	let known = known_tool_names();
	let named = tools_named_in(MAYOR_SYSTEM_PROMPT, &known);
	let exposed = exposed(OrchestratorMode::Mayor, &ModelSpec::default());
	let missing: Vec<&str> = withheld(&named, &exposed)
		.into_iter()
		.filter(|name| !MAYOR_CONTRACT_FOREIGN_TOOLS.contains(name))
		.collect();
	assert!(
		missing.is_empty(),
		"crates/swarm/mayor_system.md tells the Mayor to call tools it is not given: {missing:?}. Either \
		 stop naming them, or add them to mayor_allowed_tool_names in \
		 crates/swarm/src/prompts.rs."
	);
}

#[test]
fn native_tool_count_matches_the_root_registry() {
	assert_eq!(NATIVE_TOOL_COUNT, ROOT_NATIVE_TOOL_NAMES.len());
}

#[test]
fn every_exposed_name_is_a_mounted_native_tool() {
	for model in model_specs() {
		for mode in [OrchestratorMode::Standard, OrchestratorMode::Mayor] {
			for name in exposed(mode, &model) {
				assert!(
					ROOT_NATIVE_TOOL_NAMES.contains(&name.as_str()),
					"{mode:?}/{model:?} exposes `{name}`, which the root registry never mounts"
				);
			}
		}
	}
}

#[test]
fn no_prompt_names_a_model_of_a_provider() {
	// Which model a role runs on is the configuration's to say. A prompt that names one is
	// wrong for everyone configured otherwise, and wrong again when a preset is retired.
	let presets = [
		ModelSpec::Cheap,
		ModelSpec::Hy4,
		ModelSpec::Glm,
		ModelSpec::Kimi,
	];
	for prompt in [SYSTEM_PROMPT, LOCAL_SYSTEM_PROMPT, MAYOR_SYSTEM_PROMPT] {
		for model in &presets {
			let id = model.as_str();
			assert!(!prompt.contains(id), "a prompt names the model `{id}`");
			// The name under the provider's slash, so a prompt cannot name it half way.
			let bare = id.rsplit('/').next().unwrap_or(id);
			assert!(!prompt.contains(bare), "a prompt names the model `{bare}`");
		}
	}
}
