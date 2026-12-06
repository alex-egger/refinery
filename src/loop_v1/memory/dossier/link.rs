//! `dossier_link`: keep the relation a stored source states between two entities, and
//! the store method that keeps it, or finds the one already kept from the same source.

use std::sync::Arc;

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	Kept, NAME_MAX, Neighbour, NewRelation, cited_source, other, parse_day, parse_line,
	parse_verb, resolve_entity,
};

use crate::loop_v1::memory::{Store, closed_reason, now, open_store};

/// `dossier_link(from, to, verb, source, as_of?, note?)`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DossierLinkArgs {
	/// An entity of the dossier, by its name or one of its aliases.
	pub from: String,
	/// The entity at the other end, by its name or one of its aliases.
	pub to: String,
	/// The word the source calls the relation by: `owns`, `subsidiary_of`, `met`, `paid`.
	pub verb: String,
	/// The stored source that states the relation, cited by its number: `[S12]`, `S12` or `12`.
	pub source: String,
	/// The day the source dates the relation to, as `YYYY-MM-DD`, when it gives one.
	#[serde(default)]
	pub as_of: Option<String>,
	/// What the source says about it, in a line.
	#[serde(default)]
	pub note: Option<String>,
}

pub struct DossierLink;

impl Tool for DossierLink {
	const NAME: &'static str = "dossier_link";
	type Error = ToolExecutionError;
	type Args = DossierLinkArgs;
	type Output = String;

	fn description(&self) -> String {
		"Link two entities of the dossier, by name or alias, with the word a source calls the \
		 relation by: owns, subsidiary_of, met, paid, shipped_to. The source is kept with it, \
		 cited as [S12], with the day the source dates the relation to. Nothing is linked on \
		 resemblance: a relation without a kept source is not made, and a name that two entities \
		 hold is asked about, not guessed."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["from","to","verb","source"],"properties":{
			"from":{"type":"string","description":"An entity of the dossier, by name or alias"},
			"to":{"type":"string","description":"The entity at the other end, by name or alias"},
			"verb":{"type":"string","description":"The word the source calls the relation by: owns, subsidiary_of, met, paid"},
			"source":{"type":"string","description":"The stored source that states the relation, cited as [S12]"},
			"as_of":{"type":"string","description":"The day the source dates the relation to, as YYYY-MM-DD, when it gives one"},
			"note":{"type":"string","description":"What the source says about it, in a line"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		dossier_link_in(&args, open_store(), &now()).await
	}
}

/// The tool's answer for one file, so a test can give its own.
pub(super) async fn dossier_link_in(
	args: &DossierLinkArgs,
	store: Option<Arc<Store>>,
	stamp: &str,
) -> Result<String, ToolExecutionError> {
	let Some(store) = store else {
		return Err(other(format!(
			"dossier_link linked nothing: {}",
			closed_reason()
		)));
	};
	let from = resolve_entity(&store, &args.from, "dossier_add").await?;
	let to = resolve_entity(&store, &args.to, "dossier_add").await?;
	if from.entity.id == to.entity.id {
		return Err(other(format!(
			"a relation needs two different entities, and #{} {} is one",
			from.entity.id, from.entity.name
		)));
	}
	let verb = parse_verb(&args.verb)?;
	let (source_id, source) = cited_source(&store, &args.source).await?;
	let as_of = match args.as_of.as_deref() {
		Some(day) => parse_day(day)?,
		None => String::new(),
	};
	let note = match args.note.as_deref() {
		Some(note) => parse_line(note, "note", NAME_MAX)?,
		None => String::new(),
	};
	let kept = store
		.dossier_add_relation(&NewRelation {
			from_id: from.entity.id,
			to_id: to.entity.id,
			verb: &verb,
			source_id,
			as_of: &as_of,
			note: &note,
			stamp,
		})
		.await
		.map_err(|error| other(format!("the relation could not be kept: {error}")))?;
	let ends =
		|neighbour: &Neighbour| format!("#{} {}", neighbour.entity.id, neighbour.entity.name);
	let mut out = match &kept {
		Kept::Now(id) => format!(
			"dossier_link: {} -{verb}-> {} · from [S{source_id}] · kept as #{id} · asked {stamp}\n",
			ends(&from),
			ends(&to),
		),
		Kept::Already(id) => format!(
			"dossier_link: {} -{verb}-> {} is kept already as #{id}, stated by [S{source_id}]: \
			 another source that states it too keeps its own row · asked {stamp}\n",
			ends(&from),
			ends(&to),
		),
	};
	if !as_of.is_empty() {
		out.push_str(&format!("as of {as_of}\n"));
	}
	if !note.is_empty() {
		out.push_str(&format!("noted: {note}\n"));
	}
	out.push_str(&format!("{}\n", source.line()));
	out.push_str(
		"Every relation here is one a kept source states, with its citation; nothing is linked \
		 on resemblance.\n",
	);
	Ok(out)
}

impl Store {
	/// Keep a relation, or find the one already kept from the same source.
	pub(crate) async fn dossier_add_relation(
		&self,
		link: &NewRelation<'_>,
	) -> sqlx::Result<Kept> {
		let kept = sqlx::query!(
			r#"
			SELECT id FROM dossier_relations
			WHERE from_id = ?1 AND to_id = ?2 AND verb = ?3 AND source_id = ?4
			"#,
			link.from_id,
			link.to_id,
			link.verb,
			link.source_id
		)
		.fetch_optional(&self.pool)
		.await?;
		if let Some(kept) = kept {
			return Ok(Kept::Already(kept.id));
		}
		let kept = sqlx::query!(
			r#"
			INSERT INTO dossier_relations (from_id, to_id, verb, source_id, as_of, note, recorded_at)
			VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
			RETURNING id AS "id!: i64"
			"#,
			link.from_id,
			link.to_id,
			link.verb,
			link.source_id,
			link.as_of,
			link.note,
			link.stamp
		)
		.fetch_one(&self.pool)
		.await?;
		Ok(Kept::Now(kept.id))
	}
}
