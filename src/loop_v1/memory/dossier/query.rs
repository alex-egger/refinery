//! `dossier_query`: walk the neighbourhood of an entity, newest first, and the store
//! methods that walk it and name the sources a neighbourhood cites.

use std::{collections::BTreeMap, sync::Arc};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{DEPTH_MAX, DossierRelation, Neighbour, Neighbourhood, other, resolve_entity};

use crate::loop_v1::memory::{Store, closed_reason, now, open_store};

/// `dossier_query(name, depth)`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DossierQueryArgs {
	/// An entity of the dossier, by its name or one of its aliases.
	pub name: String,
	/// How many links to walk: 1 to 4.
	pub depth: usize,
}

pub struct DossierQuery;

impl Tool for DossierQuery {
	const NAME: &'static str = "dossier_query";
	type Error = ToolExecutionError;
	type Args = DossierQueryArgs;
	type Output = String;

	fn description(&self) -> String {
		"The neighbourhood of an entity of the dossier, by name or alias: the entities within \
		 depth links of it, and the relations among them, each with its citation and its date, \
		 newest first. The answer is what the kept sources say: a missing link means none was \
		 kept, and the dossier names no suspect."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["name","depth"],"properties":{
			"name":{"type":"string","description":"An entity of the dossier, by name or alias"},
			"depth":{"type":"integer","description":"How many links to walk, 1 to 4"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		dossier_query_in(&args, open_store(), &now()).await
	}
}

/// The tool's answer for one file, so a test can give its own.
pub(super) async fn dossier_query_in(
	args: &DossierQueryArgs,
	store: Option<Arc<Store>>,
	stamp: &str,
) -> Result<String, ToolExecutionError> {
	let Some(store) = store else {
		return Err(other(format!(
			"dossier_query answered nothing: {}",
			closed_reason()
		)));
	};
	if args.depth == 0 || args.depth > DEPTH_MAX {
		return Err(other(format!(
			"depth is 1..={DEPTH_MAX}, not {}",
			args.depth
		)));
	}
	let start = resolve_entity(&store, &args.name, "dossier_add").await?;
	let hood = store
		.dossier_neighbourhood(start, args.depth)
		.await
		.map_err(|error| other(format!("the neighbourhood could not be walked: {error}")))?;
	let mut out = format!(
		"dossier_query: {} · {} other entity(s) within {} link(s), {} walked · {} relation(s), \
		 newest first · asked {stamp}\n",
		hood.start.title(),
		hood.others.len(),
		hood.depth_asked,
		hood.depth_reached,
		hood.relations.len(),
	);
	out.push_str(&format!("{}\n", hood.start.line()));
	for neighbour in &hood.others {
		out.push_str(&format!("{}\n", neighbour.line()));
	}
	for relation in &hood.relations {
		out.push_str(&format!("{}\n", relation.line()));
	}
	let sources = store
		.dossier_sources_of(&hood)
		.await
		.map_err(|error| other(format!("the sources could not be read: {error}")))?;
	if !sources.is_empty() {
		out.push_str("the sources that spoke:\n");
		for line in sources {
			out.push_str(&line);
		}
	}
	out.push_str(
		"This is what the kept sources say: a missing link means none was kept, and the dossier \
		 names no suspect.\n",
	);
	Ok(out)
}

impl Store {
	/// The entities within `depth` links of `start`, and every relation whose ends are both in
	/// that set, newest first.
	pub(crate) async fn dossier_neighbourhood(
		&self,
		start: Neighbour,
		depth: usize,
	) -> sqlx::Result<Neighbourhood> {
		let mut seen: BTreeMap<i64, Neighbour> = BTreeMap::new();
		seen.insert(start.entity.id, start.clone());
		let mut frontier = vec![start.entity.id];
		// How many links the graph actually had: one for every round that found an entity.
		let mut reached = 0;
		for _ in 0..depth {
			let mut next = Vec::new();
			for id in &frontier {
				for relation in self.dossier_touching(*id).await? {
					let other = if relation.from_id == *id {
						relation.to_id
					} else {
						relation.from_id
					};
					if seen.contains_key(&other) {
						continue;
					}
					// A relation outlives neither of its ends, so a missing entity means a file
					// without the reference enforced; the row is left out either way.
					if let Some(entity) = self.dossier_entity(other).await? {
						let neighbour = self.dossier_neighbour(entity).await?;
						next.push(other);
						seen.insert(other, neighbour);
					}
				}
			}
			if next.is_empty() {
				break;
			}
			reached += 1;
			frontier = next;
		}
		let mut rows: Vec<DossierRelation> = Vec::new();
		for id in seen.keys().copied().collect::<Vec<_>>() {
			for relation in self.dossier_touching(id).await? {
				if seen.contains_key(&relation.from_id)
					&& seen.contains_key(&relation.to_id)
					&& !rows.iter().any(|kept| kept.id == relation.id)
				{
					rows.push(relation);
				}
			}
		}
		let mut relations = Vec::new();
		for row in rows {
			relations.push(self.dossier_relation_line(row).await?);
		}
		relations.sort_by(|a, b| {
			b.date()
				.cmp(a.date())
				.then_with(|| b.relation.id.cmp(&a.relation.id))
		});
		let others = seen
			.into_values()
			.filter(|neighbour| neighbour.entity.id != start.entity.id)
			.collect();
		Ok(Neighbourhood {
			start,
			others,
			relations,
			depth_asked: depth,
			depth_reached: reached,
		})
	}

	/// The full line of every source a neighbourhood cites, as a report shows one.
	pub(crate) async fn dossier_sources_of(
		&self,
		hood: &Neighbourhood,
	) -> sqlx::Result<Vec<String>> {
		let mut ids: Vec<i64> = vec![hood.start.entity.source_id];
		for neighbour in &hood.others {
			ids.push(neighbour.entity.source_id);
		}
		for relation in &hood.relations {
			ids.push(relation.relation.source_id);
		}
		ids.sort_unstable();
		ids.dedup();
		let mut lines = Vec::new();
		for id in ids {
			if let Some(stored) = self.by_id(id).await? {
				lines.push(format!("{}\n", stored.source.line()));
			}
		}
		Ok(lines)
	}
}
