//! DAG and `touch_paths` validation for Convoy task specifications.

use std::collections::{HashMap, HashSet};

use super::types::ConvoyTaskSpec;
use crate::contract::validate_no_amplification;
use refinery_base::Error;
use refinery_base::error::Context as _;

pub(super) fn normalize_touch_path(path: &str) -> String {
	crate::worktree::normalize_task_scope_path(path)
}

/// Returns `true` if two `touch_paths` sets overlap (exact match or directory prefix containment).
pub fn touch_paths_overlap(a: &[String], b: &[String]) -> bool {
	if a.is_empty() || b.is_empty() {
		return false;
	}
	for pa in a {
		let na = normalize_touch_path(pa);
		if na.is_empty() {
			continue;
		}
		for pb in b {
			let nb = normalize_touch_path(pb);
			if nb.is_empty() {
				continue;
			}
			if na == nb
				|| na.starts_with(&format!("{nb}/"))
				|| nb.starts_with(&format!("{na}/"))
			{
				return true;
			}
		}
	}
	false
}

/// Validate unique non-empty task IDs, valid `depends_on` edges, and acyclicity (Kahn's algorithm).
pub fn validate_convoy_specs(specs: &[ConvoyTaskSpec]) -> Result<(), Error> {
	if specs.is_empty() {
		return Err("convoy must contain at least 1 task".into());
	}

	let mut ids = HashSet::with_capacity(specs.len());
	for spec in specs {
		let id = spec.id.trim();
		if id.is_empty() {
			return Err("every convoy task must have a non-empty `id`".into());
		}
		if spec.prompt.trim().is_empty() {
			return Err(format!("convoy task `{id}` has an empty `prompt`").into());
		}
		if let Some(envelope) = &spec.autonomy {
			validate_no_amplification(None, Some(envelope))
				.context(format!("convoy task `{id}`"))?;
		}
		for path in &spec.touch_paths {
			if refinery_tools::workspace::is_protected_rel(&normalize_touch_path(path)) {
				return Err(format!(
					"convoy task `{id}` claims `{}`, which is part of the harness's own verification apparatus; no task may own it",
					path.trim()
				).into());
			}
		}
		if !ids.insert(id.to_string()) {
			return Err(format!("duplicate convoy task id `{id}`").into());
		}
	}

	let mut indegree: HashMap<&str, usize> = HashMap::with_capacity(specs.len());
	let mut dependents: HashMap<&str, Vec<&str>> = HashMap::with_capacity(specs.len());
	for spec in specs {
		let id = spec.id.trim();
		indegree.insert(id, 0);
	}

	for spec in specs {
		let id = spec.id.trim();
		for dep in &spec.depends_on {
			let dep_id = dep.trim();
			if dep_id == id {
				return Err(format!("convoy task `{id}` cannot depend on itself").into());
			}
			if !ids.contains(dep_id) {
				return Err(
					format!("convoy task `{id}` depends on unknown task `{dep_id}`").into(),
				);
			}
			*indegree.entry(id).or_insert(0) += 1;
			dependents.entry(dep_id).or_default().push(id);
		}
	}

	let mut queue: Vec<&str> = indegree
		.iter()
		.filter_map(|(&id, &deg)| (deg == 0).then_some(id))
		.collect();
	let mut visited = 0usize;
	while let Some(node) = queue.pop() {
		visited += 1;
		if let Some(children) = dependents.get(node) {
			for &child in children {
				if let Some(deg) = indegree.get_mut(child) {
					*deg -= 1;
					if *deg == 0 {
						queue.push(child);
					}
				}
			}
		}
	}

	if visited != specs.len() {
		return Err("convoy `depends_on` graph contains a dependency cycle".into());
	}
	Ok(())
}
