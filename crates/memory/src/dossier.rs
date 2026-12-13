//! The dossier: entities kept because a stored source states them, the other names they are
//! known by, and the relations a source states between them.
//!
//! The dossier comes nearest to profiling a person of anything in this harness, so it is held to
//! its own rules, and they are stated where a reader meets them. An entity is added only from a
//! stored public source — a register, a filing, an indictment, a news report — never inferred.
//! A relation is kept only when a source states it, and the citation is kept with it; nothing is
//! linked on resemblance. A query's answer says that it is what the kept sources say, that a
//! missing link means none was kept, and that it names no suspect. An entity leaves only with
//! its source's number in hand, and the removal says what was linked to it.
//!
//! `dossier_add`, `dossier_link` and `dossier_query` are the model's way in; `/dossier` is the
//! user's, and draws the neighbourhood on screen. One tool, one part: `add`, `link` and
//! `query`, each with the store methods it calls; the types, the shared checks and the rest of
//! the store methods stay here.

mod add;
mod link;
mod query;

#[cfg(test)]
mod tests;

pub use add::DossierAdd;
pub use link::DossierLink;
pub use query::DossierQuery;

use rig::tool::ToolExecutionError;

use super::{Store, date_of, sources::pattern};

/// The most characters of a name or an alias.
const NAME_MAX: usize = 120;
/// The most characters of a note.
const NOTE_MAX: usize = 400;
/// The most aliases one entity takes.
const ALIAS_MAX: usize = 8;
/// The most characters of a verb.
const VERB_MAX: usize = 40;
/// The most links a query walks from the name.
const DEPTH_MAX: usize = 4;
/// The most close names a miss suggests.
const SUGGESTED: usize = 5;

/// One entity of the dossier, as it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DossierEntity {
	pub id: i64,
	pub kind: String,
	pub name: String,
	pub note: String,
	/// The kept source the entity was added from.
	pub source_id: i64,
	pub added_at: String,
}

/// An entity with the other names it is known by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbour {
	pub entity: DossierEntity,
	pub aliases: Vec<String>,
}

impl Neighbour {
	/// `#12 person Ada Kernel`.
	pub fn title(&self) -> String {
		format!(
			"#{} {} {}",
			self.entity.id, self.entity.kind, self.entity.name
		)
	}

	/// The line an answer shows: the entity, its source, its other names and its note.
	pub(crate) fn line(&self) -> String {
		let mut line = format!("{} · from [S{}]", self.title(), self.entity.source_id);
		if !self.aliases.is_empty() {
			line.push_str(&format!(" · also: {}", self.aliases.join(", ")));
		}
		if !self.entity.note.is_empty() {
			line.push_str(&format!(" · noted: {}", self.entity.note));
		}
		line
	}
}

/// One relation as it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DossierRelation {
	pub id: i64,
	pub from_id: i64,
	pub to_id: i64,
	pub verb: String,
	/// The kept source that states the relation.
	pub source_id: i64,
	/// The date the source dates it to, empty when it dates none.
	pub as_of: String,
	pub note: String,
	pub recorded_at: String,
}

/// A relation with the names at its ends, as an answer or a drawing shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationLine {
	pub relation: DossierRelation,
	pub from_name: String,
	pub from_kind: String,
	pub to_name: String,
	pub to_kind: String,
	/// The day the source was kept, when the source itself dates the relation to no day.
	pub kept_on: String,
}

impl RelationLine {
	/// The date the answer shows: what the source dates the relation to, else the day it was
	/// kept.
	pub fn date(&self) -> &str {
		if self.relation.as_of.is_empty() {
			&self.kept_on
		} else {
			&self.relation.as_of
		}
	}

	/// `#12 Ada Kernel -owns-> #13 Kernel Systems · 2019-06-01 · [S7]`
	pub(crate) fn line(&self) -> String {
		let mut line = format!(
			"#{} {} -{}-> #{} {} · {} · [S{}]",
			self.relation.from_id,
			self.from_name,
			self.relation.verb,
			self.relation.to_id,
			self.to_name,
			self.date(),
			self.relation.source_id,
		);
		if !self.relation.note.is_empty() {
			line.push_str(&format!(" · noted: {}", self.relation.note));
		}
		line
	}

	/// The number, name and kind of the entity at the other end of the relation from `id`.
	pub fn other(&self, id: i64) -> (i64, &str, &str) {
		if self.relation.from_id == id {
			(
				self.relation.to_id,
				self.to_name.as_str(),
				self.to_kind.as_str(),
			)
		} else {
			(
				self.relation.from_id,
				self.from_name.as_str(),
				self.from_kind.as_str(),
			)
		}
	}
}

/// The entities within `depth` links of a name, and the relations among them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbourhood {
	pub start: Neighbour,
	/// The rest, in the order the links were walked.
	pub others: Vec<Neighbour>,
	/// The relations whose ends are both in the neighbourhood, newest first.
	pub relations: Vec<RelationLine>,
	/// How many links were asked for.
	pub depth_asked: usize,
	/// How many links the graph actually had.
	pub depth_reached: usize,
}

/// What came of keeping a relation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kept {
	Now(i64),
	Already(i64),
}

/// A relation to keep, as the link tool states it.
pub(crate) struct NewRelation<'a> {
	pub from_id: i64,
	pub to_id: i64,
	pub verb: &'a str,
	/// The kept source that states the relation.
	pub source_id: i64,
	/// The day the source dates it to, empty when it dates none.
	pub as_of: &'a str,
	pub note: &'a str,
	/// When this run recorded it.
	pub stamp: &'a str,
}

/// A sentence for a refusal that says what to do.
fn other(text: String) -> ToolExecutionError {
	ToolExecutionError::other(text)
}

/// The number a citation names: `[S12]`, `S12` or `12`.
pub fn cited_number(word: &str) -> Option<i64> {
	let word = word.trim();
	let word = word.strip_prefix('[').unwrap_or(word);
	let word = word.strip_suffix(']').unwrap_or(word);
	let word = word
		.strip_prefix('s')
		.or_else(|| word.strip_prefix('S'))
		.unwrap_or(word);
	(!word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit()))
		.then(|| word.parse().ok())
		.flatten()
}

/// The word the tool takes for a kind, as it is stored.
fn parse_kind(word: &str) -> Result<&'static str, ToolExecutionError> {
	match word.trim().to_ascii_lowercase().as_str() {
		"person" | "people" | "individual" => Ok("person"),
		"organisation" | "organization" | "org" | "company" | "firm" => Ok("organisation"),
		"place" | "location" | "area" => Ok("place"),
		"event" | "incident" => Ok("event"),
		"vessel" | "ship" => Ok("vessel"),
		"aircraft" | "plane" => Ok("aircraft"),
		"programme" | "program" | "project" => Ok("programme"),
		_ => Err(other(format!(
			"kind is person, organisation, place, event, vessel, aircraft or programme, not \
			 {word:?}"
		))),
	}
}

/// A verb as it is stored: one lower-case word, as `subsidiary_of`.
fn parse_verb(word: &str) -> Result<String, ToolExecutionError> {
	let verb = word
		.split_whitespace()
		.collect::<Vec<_>>()
		.join("_")
		.to_ascii_lowercase();
	let verb: String = verb
		.chars()
		.filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
		.collect();
	if verb.is_empty() {
		return Err(other(
			"a relation needs the word a source calls it by, as owns, subsidiary_of or met, in \
			 verb"
				.to_string(),
		));
	}
	if verb.chars().count() > VERB_MAX {
		return Err(other(format!(
			"verb is at most {VERB_MAX} characters, not {}",
			verb.chars().count()
		)));
	}
	Ok(verb)
}

/// One line of at most `max` characters, as a name, an alias or a note is kept.
fn parse_line(word: &str, what: &str, max: usize) -> Result<String, ToolExecutionError> {
	let line = word.trim();
	if line.is_empty() {
		return Err(other(format!("{what} is empty")));
	}
	if line.chars().count() > max || line.chars().any(char::is_control) {
		return Err(other(format!(
			"{what} is one line of at most {max} characters, not {line:?}"
		)));
	}
	Ok(line.to_string())
}

/// A day as `YYYY-MM-DD`, the only form the dossier keeps.
fn parse_day(word: &str) -> Result<String, ToolExecutionError> {
	let day = word.trim();
	let ok = day.len() == 10
		&& day.as_bytes()[4] == b'-'
		&& day.as_bytes()[7] == b'-'
		&& day
			.bytes()
			.enumerate()
			.all(|(at, byte)| at == 4 || at == 7 || byte.is_ascii_digit());
	if !ok {
		return Err(other(format!("as_of is a day as YYYY-MM-DD, not {day:?}")));
	}
	Ok(day.to_string())
}

/// The kept source a citation names, or the sentence that says why there is none.
async fn cited_source(
	store: &Store,
	word: &str,
) -> Result<(i64, super::sources::Source), ToolExecutionError> {
	let Some(id) = cited_number(word) else {
		return Err(other(format!(
			"source is the citation of a kept source, as [S12], S12 or 12, not {word:?}"
		)));
	};
	let found = store
		.by_id(id)
		.await
		.map_err(|error| other(format!("the sources could not be read: {error}")))?;
	match found {
		Some(stored) => Ok((stored.source.id, stored.source)),
		None => Err(other(format!(
			"no kept source is numbered {id}: the tools that fetch keep what they find as [S#], \
			 and the dossier cites one of those. Fetch what states it with web_fetch, feed_read \
			 or library_add first, then cite it"
		))),
	}
}

/// The entity a name or an alias names, or the sentences that ask instead of guessing. A name
/// two entities hold is asked about, never guessed.
pub fn resolve_entity<'a>(
	store: &'a Store,
	word: &'a str,
	added_by: &'a str,
) -> refinery_base::BoxedFuture<'a, Result<Neighbour, ToolExecutionError>> {
	std::boxed::Box::pin(resolve_entity_chain(store, word, added_by))
}

async fn resolve_entity_chain(
	store: &Store,
	word: &str,
	added_by: &str,
) -> Result<Neighbour, ToolExecutionError> {
	let mut found = store
		.dossier_lookup(word)
		.await
		.map_err(|error| other(format!("the dossier could not be read: {error}")))?;
	if found.len() == 1 {
		return Ok(found
			.pop()
			.unwrap_or_else(|| unreachable("the lookup answered one")));
	}
	if found.is_empty() {
		let mut out = format!("no entity named {word:?} is kept in the dossier");
		if let Some(words) = pattern(word) {
			let similar = store
				.dossier_similar(&words, SUGGESTED)
				.await
				.unwrap_or_default();
			if !similar.is_empty() {
				let names = similar
					.iter()
					.map(|entity| format!("#{} {} ({})", entity.id, entity.name, entity.kind))
					.collect::<Vec<_>>()
					.join(", ");
				out.push_str(&format!("; names kept that hold those words: {names}"));
			}
		}
		out.push_str(&format!(
			". Add it with {added_by} when a stored source states it"
		));
		return Err(other(out));
	}
	let named = found
		.iter()
		.map(|neighbour| neighbour.title())
		.collect::<Vec<_>>()
		.join(" and ");
	Err(other(format!(
		"the name {word:?} is kept by more than one entity: {named}. Name one of them in full, \
		 or give one of them a fresh alias with dossier_add, so the two can be told apart"
	)))
}

/// A shape the match above makes unreachable; a panic here would be a bug in the match.
fn unreachable(what: &str) -> Neighbour {
	panic!("{what}, but the list came back empty")
}

// ---------------------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------------------

impl Store {
	/// Every entity the word names, by name and by alias. More than one is asked about, never
	/// guessed.
	pub(crate) async fn dossier_lookup(&self, word: &str) -> sqlx::Result<Vec<Neighbour>> {
		let mut found: Vec<Neighbour> = Vec::new();
		let by_name = sqlx::query_as!(
			DossierEntity,
			r#"
			SELECT id, kind, name, note, source_id, added_at
			FROM dossier_entities
			WHERE lower(name) = lower(?1)
			"#,
			word
		)
		.fetch_all(&self.pool)
		.await?;
		for entity in by_name {
			let aliases = self.dossier_aliases(entity.id).await?;
			found.push(Neighbour { entity, aliases });
		}
		let by_alias = sqlx::query_as!(
			DossierEntity,
			r#"
			SELECT e.id, e.kind, e.name, e.note, e.source_id, e.added_at
			FROM dossier_aliases a
			JOIN dossier_entities e ON e.id = a.entity_id
			WHERE lower(a.alias) = lower(?1)
			"#,
			word
		)
		.fetch_all(&self.pool)
		.await?;
		for entity in by_alias {
			if found.iter().any(|kept| kept.entity.id == entity.id) {
				continue;
			}
			let aliases = self.dossier_aliases(entity.id).await?;
			found.push(Neighbour { entity, aliases });
		}
		Ok(found)
	}

	/// The entities whose name or note matches `pattern` best, for suggesting on a miss.
	pub(crate) async fn dossier_similar(
		&self,
		pattern: &str,
		limit: usize,
	) -> sqlx::Result<Vec<DossierEntity>> {
		if pattern.is_empty() {
			return Ok(Vec::new());
		}
		sqlx::query_as!(
			DossierEntity,
			r#"
			SELECT e.id, e.kind, e.name, e.note, e.source_id, e.added_at
			FROM dossier_entities_fts
			JOIN dossier_entities e ON e.id = dossier_entities_fts.rowid
			WHERE dossier_entities_fts MATCH ?1
			ORDER BY bm25(dossier_entities_fts)
			LIMIT ?2
			"#,
			pattern,
			limit as i64
		)
		.fetch_all(&self.pool)
		.await
	}

	/// The other names an entity is known by, in the order they were given.
	pub(crate) async fn dossier_aliases(&self, entity_id: i64) -> sqlx::Result<Vec<String>> {
		sqlx::query!(
			r#"SELECT alias FROM dossier_aliases WHERE entity_id = ?1 ORDER BY rowid"#,
			entity_id
		)
		.fetch_all(&self.pool)
		.await
		.map(|rows| rows.into_iter().map(|row| row.alias).collect())
	}

	/// An entity with its aliases.
	pub(crate) async fn dossier_neighbour(
		&self,
		entity: DossierEntity,
	) -> sqlx::Result<Neighbour> {
		let aliases = self.dossier_aliases(entity.id).await?;
		Ok(Neighbour { entity, aliases })
	}

	/// One entity by its number.
	pub(crate) async fn dossier_entity(&self, id: i64) -> sqlx::Result<Option<DossierEntity>> {
		sqlx::query_as!(
			DossierEntity,
			r#"SELECT id, kind, name, note, source_id, added_at FROM dossier_entities WHERE id = ?1"#,
			id
		)
		.fetch_optional(&self.pool)
		.await
	}

	/// The relations that touch an entity, from either end.
	pub(crate) async fn dossier_touching(
		&self,
		entity_id: i64,
	) -> sqlx::Result<Vec<DossierRelation>> {
		sqlx::query_as!(
			DossierRelation,
			r#"
			SELECT id, from_id, to_id, verb, source_id, as_of, note, recorded_at
			FROM dossier_relations
			WHERE from_id = ?1 OR to_id = ?1
			"#,
			entity_id
		)
		.fetch_all(&self.pool)
		.await
	}

	/// A relation with the names at its ends, and the day its source was kept.
	async fn dossier_relation_line(
		&self,
		relation: DossierRelation,
	) -> sqlx::Result<RelationLine> {
		let from = self
			.dossier_entity(relation.from_id)
			.await?
			.unwrap_or_else(|| ghost(relation.from_id));
		let to = self
			.dossier_entity(relation.to_id)
			.await?
			.unwrap_or_else(|| ghost(relation.to_id));
		let kept_on = self
			.by_id(relation.source_id)
			.await?
			.map(|stored| {
				date_of(&stored.source.fetched_at)
					.unwrap_or_default()
					.to_string()
			})
			.unwrap_or_default();
		Ok(RelationLine {
			from_name: from.name,
			from_kind: from.kind,
			to_name: to.name,
			to_kind: to.kind,
			relation,
			kept_on,
		})
	}

	/// Every entity and every relation, for `/dossier export` without a name.
	pub fn dossier_all<'a>(
		&'a self,
	) -> refinery_base::BoxedFuture<'a, sqlx::Result<(Vec<Neighbour>, Vec<RelationLine>)>>
	{
		std::boxed::Box::pin(self.dossier_all_chain())
	}

	async fn dossier_all_chain(&self) -> sqlx::Result<(Vec<Neighbour>, Vec<RelationLine>)> {
		let entities = sqlx::query_as!(
			DossierEntity,
			r#"SELECT id, kind, name, note, source_id, added_at FROM dossier_entities ORDER BY id"#
		)
		.fetch_all(&self.pool)
		.await?;
		let mut neighbours = Vec::new();
		for entity in entities {
			neighbours.push(self.dossier_neighbour(entity).await?);
		}
		let rows = sqlx::query_as!(
			DossierRelation,
			r#"SELECT id, from_id, to_id, verb, source_id, as_of, note, recorded_at
			   FROM dossier_relations ORDER BY id"#
		)
		.fetch_all(&self.pool)
		.await?;
		let mut relations = Vec::new();
		for row in rows {
			relations.push(self.dossier_relation_line(row).await?);
		}
		relations.sort_by(|a, b| {
			b.date()
				.cmp(a.date())
				.then_with(|| b.relation.id.cmp(&a.relation.id))
		});
		Ok((neighbours, relations))
	}

	/// Remove an entity, and answer with what was linked to it. Only the number of the source
	/// the entity was added from, checked here, gets this far.
	pub fn dossier_remove_checked<'a>(
		&'a self,
		entity_id: i64,
		cited: i64,
	) -> refinery_base::BoxedFuture<'a, Result<String, String>> {
		std::boxed::Box::pin(self.dossier_remove_checked_chain(entity_id, cited))
	}

	async fn dossier_remove_checked_chain(
		&self,
		entity_id: i64,
		cited: i64,
	) -> Result<String, String> {
		let entity = self
			.dossier_entity(entity_id)
			.await
			.map_err(|error| format!("the dossier could not be read: {error}"))?
			.ok_or_else(|| format!("no entity #{entity_id} is kept in the dossier"))?;
		if entity.source_id != cited {
			return Err(format!(
				"#{id} {kind} {name} leaves only with the number of the source it was added \
				 from, in hand: it was added from [S{from}], and [S{cited}] names another \
				 source. Nothing was removed",
				id = entity.id,
				kind = entity.kind,
				name = entity.name,
				from = entity.source_id,
			));
		}
		let neighbour = self
			.dossier_neighbour(entity)
			.await
			.map_err(|error| format!("the dossier could not be read: {error}"))?;
		let linked = self
			.dossier_remove(entity_id)
			.await
			.map_err(|error| format!("the entity could not be removed: {error}"))?;
		let mut out = format!(
			"dossier_remove: {} removed · kept from [S{}]\n",
			neighbour.title(),
			neighbour.entity.source_id,
		);
		if !neighbour.aliases.is_empty() {
			out.push_str(&format!(
				"also removed: the alias {}\n",
				neighbour.aliases.join(", the alias ")
			));
		}
		if linked.is_empty() {
			out.push_str("nothing was linked to it.\n");
		} else {
			out.push_str(&format!(
				"what was linked to it, {} relation(s), newest first:\n",
				linked.len()
			));
			for line in &linked {
				out.push_str(&format!("{}\n", line.line()));
			}
		}
		Ok(out)
	}

	/// Remove an entity and its aliases and relations. The checks and the answer are
	/// [`Store::dossier_remove_checked`]'s.
	async fn dossier_remove(&self, entity_id: i64) -> sqlx::Result<Vec<RelationLine>> {
		let mut rows: Vec<DossierRelation> = Vec::new();
		for relation in self.dossier_touching(entity_id).await? {
			if !rows.iter().any(|kept| kept.id == relation.id) {
				rows.push(relation);
			}
		}
		let mut lines = Vec::new();
		for row in rows {
			lines.push(self.dossier_relation_line(row).await?);
		}
		lines.sort_by(|a, b| {
			b.date()
				.cmp(a.date())
				.then_with(|| b.relation.id.cmp(&a.relation.id))
		});
		// The rows that point at the entity go first: a test's file may not enforce the
		// reference.
		let mut tx = self.pool.begin().await?;
		sqlx::query!(
			r#"DELETE FROM dossier_relations WHERE from_id = ?1 OR to_id = ?1"#,
			entity_id
		)
		.execute(&mut *tx)
		.await?;
		sqlx::query!(
			r#"DELETE FROM dossier_aliases WHERE entity_id = ?1"#,
			entity_id
		)
		.execute(&mut *tx)
		.await?;
		sqlx::query!(r#"DELETE FROM dossier_entities WHERE id = ?1"#, entity_id)
			.execute(&mut *tx)
			.await?;
		tx.commit().await?;
		Ok(lines)
	}
}

/// A stand-in for an entity the file has lost: the name is gone, the number is not.
fn ghost(id: i64) -> DossierEntity {
	DossierEntity {
		id,
		kind: String::new(),
		name: String::new(),
		note: String::new(),
		source_id: 0,
		added_at: String::new(),
	}
}
