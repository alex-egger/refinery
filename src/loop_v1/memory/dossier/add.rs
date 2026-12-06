//! `dossier_add`: keep an entity the stored source states, with the other names the
//! source gives it, and the store methods that keep it and find who holds a name.

use std::sync::Arc;

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	ALIAS_MAX, DossierEntity, NAME_MAX, NOTE_MAX, Neighbour, cited_source, other, parse_kind,
	parse_line,
};

use crate::loop_v1::memory::{Store, closed_reason, now, open_store};

/// `dossier_add(kind, name, source, aliases?, note?)`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DossierAddArgs {
	/// `person`, `organisation`, `place`, `event`, `vessel`, `aircraft` or `programme`.
	pub kind: String,
	/// The name the source calls it, as one line.
	pub name: String,
	/// The stored source that states it, cited by its number: `[S12]`, `S12` or `12`.
	pub source: String,
	/// Other names the source gives it, each one line.
	#[serde(default)]
	pub aliases: Option<Vec<String>>,
	/// What the source says, in a line or two.
	#[serde(default)]
	pub note: Option<String>,
}

pub struct DossierAdd;

impl Tool for DossierAdd {
	const NAME: &'static str = "dossier_add";
	type Error = ToolExecutionError;
	type Args = DossierAddArgs;
	type Output = String;

	fn description(&self) -> String {
		"Add an entity to the dossier: a person, an organisation, a place, an event, a vessel, an \
		 aircraft or a programme, with its other names and a note. It is kept only because a \
		 stored source states it, cited as [S12] — a public register, a filing, an indictment or \
		 a news report. A person is never inferred, and a name already kept is not added twice."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["kind","name","source"],"properties":{
			"kind":{"type":"string","enum":["person","organisation","place","event","vessel","aircraft","programme"],"description":"What kind of entity it is"},
			"name":{"type":"string","description":"The name the source calls it, as one line"},
			"source":{"type":"string","description":"The stored source that states it, cited as [S12]"},
			"aliases":{"type":"array","items":{"type":"string"},"description":"Other names the source gives it, each one line"},
			"note":{"type":"string","description":"What the source says, in a line or two"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		dossier_add_in(&args, open_store(), &now()).await
	}
}

/// The tool's answer for one file, so a test can give its own.
pub(super) async fn dossier_add_in(
	args: &DossierAddArgs,
	store: Option<Arc<Store>>,
	stamp: &str,
) -> Result<String, ToolExecutionError> {
	let Some(store) = store else {
		return Err(other(format!(
			"dossier_add kept nothing: {}",
			closed_reason()
		)));
	};
	let kind = parse_kind(&args.kind)?;
	let name = parse_line(&args.name, "name", NAME_MAX)?;
	let note = match args.note.as_deref() {
		Some(note) => parse_line(note, "note", NOTE_MAX)?,
		None => String::new(),
	};
	let (source_id, source) = cited_source(&store, &args.source).await?;
	if let Some(kept) = store
		.dossier_holder(&name)
		.await
		.map_err(|error| other(format!("the dossier could not be read: {error}")))?
	{
		return Err(other(format!(
			"{name} is already kept as {} from [S{}]: another wording of the same entity goes in \
			 as an alias, and the entity leaves only with the number of its own source, [S{}], in \
			 hand",
			kept.title(),
			kept.entity.source_id,
			kept.entity.source_id,
		)));
	}
	let aliases = match &args.aliases {
		Some(aliases) if aliases.len() > ALIAS_MAX => {
			return Err(other(format!(
				"at most {ALIAS_MAX} aliases are kept, not {}",
				aliases.len()
			)));
		}
		Some(aliases) => {
			let mut parsed = Vec::new();
			for alias in aliases {
				let alias = parse_line(alias, "an alias", NAME_MAX)?;
				if let Some(kept) = store.dossier_holder(&alias).await.map_err(|error| {
					other(format!("the dossier could not be read: {error}"))
				})? {
					return Err(other(format!(
						"{alias} is already kept as {}: one name points at one entity, so a \
						 citation is never guessed",
						kept.title()
					)));
				}
				parsed.push(alias);
			}
			parsed
		}
		None => Vec::new(),
	};
	let id = store
		.dossier_add_entity(kind, &name, &note, source_id, stamp)
		.await
		.map_err(|error| other(format!("the entity could not be kept: {error}")))?;
	for alias in &aliases {
		store
			.dossier_add_alias(id, alias)
			.await
			.map_err(|error| other(format!("the alias could not be kept: {error}")))?;
	}
	let mut out =
		format!("dossier_add: #{id} {kind} {name} · from [S{source_id}] · asked {stamp}\n");
	if !aliases.is_empty() {
		out.push_str(&format!("aliases: {}\n", aliases.join(", ")));
	}
	if !note.is_empty() {
		out.push_str(&format!("noted: {note}\n"));
	}
	out.push_str(&format!("{}\n", source.line()));
	out.push_str(
		"The dossier holds what its kept sources state: a person is added only from a stored \
		 public source — a register, a filing, an indictment, a news report — never inferred.\n",
	);
	Ok(out)
}

impl Store {
	/// The entity that name or alias is held by, whichever way it is held.
	pub(crate) async fn dossier_holder(&self, word: &str) -> sqlx::Result<Option<Neighbour>> {
		let by_name = sqlx::query_as!(
			DossierEntity,
			r#"
			SELECT id, kind, name, note, source_id, added_at
			FROM dossier_entities
			WHERE lower(name) = lower(?1)
			"#,
			word
		)
		.fetch_optional(&self.pool)
		.await?;
		if let Some(entity) = by_name {
			return self.dossier_neighbour(entity).await.map(Some);
		}
		let by_alias = sqlx::query_as!(
			DossierEntity,
			r#"
			SELECT e.id, e.kind, e.name, e.note, e.source_id, e.added_at
			FROM dossier_aliases a
			JOIN dossier_entities e ON e.id = a.entity_id
			WHERE lower(a.alias) = lower(?1)
			LIMIT 1
			"#,
			word
		)
		.fetch_optional(&self.pool)
		.await?;
		match by_alias {
			Some(entity) => self.dossier_neighbour(entity).await.map(Some),
			None => Ok(None),
		}
	}

	/// Keep an entity, and answer with its number. The checks for a name already held are the
	/// tool's, before this runs.
	pub(crate) async fn dossier_add_entity(
		&self,
		kind: &str,
		name: &str,
		note: &str,
		source_id: i64,
		stamp: &str,
	) -> sqlx::Result<i64> {
		sqlx::query!(
			r#"
			INSERT INTO dossier_entities (kind, name, note, source_id, added_at)
			VALUES (?1, ?2, ?3, ?4, ?5)
			RETURNING id AS "id!: i64"
			"#,
			kind,
			name,
			note,
			source_id,
			stamp
		)
		.fetch_one(&self.pool)
		.await
		.map(|kept| kept.id)
	}

	/// Give an entity another name. The same wording of the same entity is one alias.
	pub(crate) async fn dossier_add_alias(
		&self,
		entity_id: i64,
		alias: &str,
	) -> sqlx::Result<()> {
		sqlx::query!(
			r#"
			INSERT INTO dossier_aliases (entity_id, alias) VALUES (?1, ?2)
			ON CONFLICT (entity_id, alias) DO NOTHING
			"#,
			entity_id,
			alias
		)
		.execute(&self.pool)
		.await?;
		Ok(())
	}
}
