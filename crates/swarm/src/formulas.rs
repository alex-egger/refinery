//! Parameterized workflow templates (`formulas`) expanding into Convoy DAG waves over Git worktrees.

use super::convoy::ConvoyTaskSpec;
use refinery_base::Error;

/// Metadata describing a built-in swarm formula.
#[derive(Debug, Clone)]
pub struct FormulaDescriptor {
	pub name: &'static str,
	pub summary: &'static str,
}

pub const BUILTIN_FORMULAS: &[FormulaDescriptor] = &[
	FormulaDescriptor {
		name: "recon-plan-execute",
		summary: "Scout reconnaissance -> isolated Git-worktree Polecat execution -> Refinery verification",
	},
	FormulaDescriptor {
		name: "implement-and-verify",
		summary: "Implementation Polecat in Git worktree -> dedicated unit/integration test Polecat",
	},
	FormulaDescriptor {
		name: "parallel-module-sweep",
		summary: "Fan out independent Git-worktree Polecats across disjoint `targets` paths concurrently",
	},
	FormulaDescriptor {
		name: "bug-hunt-fix",
		summary: "Root-cause Scout -> minimal reproduction + surgical fix Polecat in Git worktree",
	},
];

/// Expand a named formula into a validated list of [`ConvoyTaskSpec`] nodes.
pub fn instantiate_formula(
	formula: &str,
	goal: &str,
	targets: &[String],
	acceptance_filter: Option<String>,
) -> Result<Vec<ConvoyTaskSpec>, Error> {
	let goal_trimmed = goal.trim();
	if goal_trimmed.is_empty() {
		return Err("formula `goal` must not be empty".into());
	}
	// Every formula below creates at least one mutation-capable task, and such a task must name
	// the paths it owns.
	if targets.iter().all(|target| target.trim().is_empty()) {
		return Err(format!(
			"formula `{formula}` requires non-empty `targets`: the tasks it creates change files, so each must name the paths it owns"
		).into());
	}

	match formula.trim().to_ascii_lowercase().as_str() {
		"recon-plan-execute" | "recon_plan_execute" => {
			let scope_note = if targets.is_empty() {
				"relevant modules".to_string()
			} else {
				targets.join(", ")
			};
			Ok(vec![
				ConvoyTaskSpec {
					id: "recon".into(),
					title: "Codebase reconnaissance".into(),
					prompt: format!(
						"Perform fast surgical reconnaissance for: {goal_trimmed}\n\
						 Focus areas: {scope_note}.\n\
						 Return exact file paths, `LINE#HASH` anchors, trait/struct signatures, and test modules."
					),
					role: Some("research".into()),
					max_turns: Some(30),
					..Default::default()
				},
				ConvoyTaskSpec {
					id: "execute".into(),
					title: "Execute wave".into(),
					prompt: format!(
						"Using the upstream `recon` report, implement: {goal_trimmed}\n\
						 Stay within the declared targets, verify your changes, and return exact artifacts for Refinery."
					),
					role: Some("polecat".into()),
					depends_on: vec!["recon".into()],
					touch_paths: targets.to_vec(),
					acceptance_filter,
					max_turns: Some(60),
					..Default::default()
				},
			])
		}
		"implement-and-verify" | "implement_and_verify" => Ok(vec![
			ConvoyTaskSpec {
				id: "impl".into(),
				title: "Implement feature".into(),
				prompt: format!(
					"Implement the following cleanly within scope and verify compilation with `cargo_check`:\n{goal_trimmed}"
				),
				role: Some("polecat".into()),
				touch_paths: targets.to_vec(),
				acceptance_filter: acceptance_filter.clone(),
				max_turns: Some(45),
				..Default::default()
			},
			ConvoyTaskSpec {
				id: "tests".into(),
				title: "Add unit tests & edge-case coverage".into(),
				prompt: format!(
					"Review the upstream implementation summary and add/strengthen targeted unit tests for:\n{goal_trimmed}\n\
					 Run `cargo_test` to confirm green execution."
				),
				role: Some("polecat".into()),
				depends_on: vec!["impl".into()],
				touch_paths: targets.to_vec(),
				acceptance_filter,
				max_turns: Some(40),
				..Default::default()
			},
		]),
		"parallel-module-sweep" | "parallel_module_sweep" => {
			Ok(targets
				.iter()
				.enumerate()
				.map(|(i, target)| ConvoyTaskSpec {
					id: format!("sweep-{}", i + 1),
					title: format!("Sweep `{target}`"),
					prompt: format!(
						"Apply the following objective strictly within `{target}` and verify with `cargo_check`:\n{goal_trimmed}"
					),
					role: Some("polecat".into()),
					touch_paths: vec![target.clone()],
					acceptance_filter: acceptance_filter.clone(),
					max_turns: Some(40),
					..Default::default()
				})
				.collect())
		}
		"bug-hunt-fix" | "bug_hunt_fix" => Ok(vec![
			ConvoyTaskSpec {
				id: "diagnose".into(),
				title: "Root-cause diagnosis".into(),
				prompt: format!(
					"Locate the exact root cause, call chain, and `LINE#HASH` anchors for bug:\n{goal_trimmed}"
				),
				role: Some("research".into()),
				max_turns: Some(25),
				..Default::default()
			},
			ConvoyTaskSpec {
				id: "fix".into(),
				title: "Fix bug & add regression test".into(),
				prompt: format!(
					"Using the upstream root-cause diagnosis, implement a minimal surgical fix and regression test for:\n{goal_trimmed}"
				),
				role: Some("polecat".into()),
				depends_on: vec!["diagnose".into()],
				touch_paths: targets.to_vec(),
				acceptance_filter,
				max_turns: Some(45),
				..Default::default()
			},
		]),
		other => {
			let valid: Vec<&str> = BUILTIN_FORMULAS.iter().map(|f| f.name).collect();
			Err(format!(
				"unknown formula `{other}` (available: {})",
				valid.join(", ")
			).into())
		}
	}
}

#[cfg(test)]
mod tests;
