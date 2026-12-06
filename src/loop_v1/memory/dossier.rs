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
//! user's, and draws the neighbourhood on screen.

use std::{collections::BTreeMap, sync::Arc};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Store, closed_reason, date_of, now, open_store, sources::pattern};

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
pub(crate) struct DossierEntity {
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
pub(crate) struct Neighbour {
	pub entity: DossierEntity,
	pub aliases: Vec<String>,
}

impl Neighbour {
	/// `#12 person Ada Kernel`.
	pub(crate) fn title(&self) -> String {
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
pub(crate) struct DossierRelation {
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
pub(crate) struct RelationLine {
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
	pub(crate) fn date(&self) -> &str {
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
	pub(crate) fn other(&self, id: i64) -> (i64, &str, &str) {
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
pub(crate) struct Neighbourhood {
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
pub(crate) fn cited_number(word: &str) -> Option<i64> {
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
pub(crate) async fn resolve_entity(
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
// The tools
// ---------------------------------------------------------------------------------------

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
pub(crate) async fn dossier_add_in(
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
pub(crate) async fn dossier_link_in(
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
pub(crate) async fn dossier_query_in(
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

// ---------------------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------------------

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
	pub(crate) async fn dossier_all(
		&self,
	) -> sqlx::Result<(Vec<Neighbour>, Vec<RelationLine>)> {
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

	/// Remove an entity, and answer with what was linked to it. Only the number of the source
	/// the entity was added from, checked here, gets this far.
	pub(crate) async fn dossier_remove_checked(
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

#[cfg(test)]
mod tests {
	use sqlx::SqlitePool;

	use super::*;
	use crate::loop_v1::memory::{Origin, sources::NewSource, sources::Unit};

	/// The day every kept source is backdated to, so the answers are compared exactly.
	const KEPT_ON: &str = "2026-12-01";

	/// A store whose tables are in place.
	fn app(pool: SqlitePool) -> Store {
		Store::on(pool, "/work/app")
	}

	/// The tests reach a store through the same `Arc` the tools take.
	fn store_arc(store: &Store) -> Arc<Store> {
		Arc::new(Store::on(store.pool.clone(), "/work/app"))
	}

	/// Keep a source to cite, backdated to [`KEPT_ON`], and answer with its number.
	async fn keep(store: &Store, name: &str) -> i64 {
		let id = store
			.put(&NewSource {
				url: &format!("https://a.test/{name}"),
				final_url: &format!("https://a.test/{name}"),
				origin: Origin::Web,
				published_at: "",
				path: "",
				title: name,
				content_type: "text/html",
				sha256: "0000".to_string(),
				status: 200,
				bytes: 100,
				units: vec![Unit {
					label: "block 1".to_string(),
					text: "What states the fact.".to_string(),
				}],
			})
			.await
			.unwrap();
		sqlx::query("UPDATE sources SET fetched_at = ?1 WHERE id = ?2")
			.bind(format!("{KEPT_ON}T00:00:00Z"))
			.bind(id)
			.execute(&store.pool)
			.await
			.unwrap();
		id
	}

	/// Add an entity through the tool's own path, so the checks run with it.
	async fn added(
		store: &Store,
		kind: &str,
		name: &str,
		source: &str,
		aliases: &[&str],
	) -> Result<String, ToolExecutionError> {
		dossier_add_in(
			&DossierAddArgs {
				kind: kind.to_string(),
				name: name.to_string(),
				source: source.to_string(),
				aliases: Some(aliases.iter().map(|alias| alias.to_string()).collect()),
				note: None,
			},
			Some(store_arc(store)),
			"2026-12-06T02:03:00Z",
		)
		.await
	}

	/// Link two kept names through the tool's own path.
	async fn linked(store: &Store, from: &str, to: &str, verb: &str, source: &str) {
		dossier_link_in(
			&DossierLinkArgs {
				from: from.to_string(),
				to: to.to_string(),
				verb: verb.to_string(),
				source: source.to_string(),
				as_of: None,
				note: None,
			},
			Some(store_arc(store)),
			"2026-12-06T02:03:00Z",
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	}

	#[test]
	fn a_citation_a_number_and_a_word_are_read_alike() {
		assert_eq!(cited_number("[S12]"), Some(12));
		assert_eq!(cited_number(" s7 "), Some(7));
		assert_eq!(cited_number("12"), Some(12));
		// A bracket left open is forgiven: the number is what matters.
		assert_eq!(cited_number("[S12"), Some(12));
		assert_eq!(cited_number("S"), None);
		assert_eq!(cited_number("source 12"), None);
	}

	#[test]
	fn kinds_verbs_days_and_names_take_the_form_the_file_keeps() {
		assert_eq!(parse_kind(" Person ").unwrap(), "person");
		assert_eq!(parse_kind("company").unwrap(), "organisation");
		assert_eq!(parse_kind("ship").unwrap(), "vessel");
		assert!(parse_kind("thought").is_err());
		assert_eq!(parse_verb("Subsidiary Of").unwrap(), "subsidiary_of");
		assert_eq!(parse_verb("  met  ").unwrap(), "met");
		assert!(parse_verb("*").is_err());
		assert_eq!(parse_day("2024-03-15").unwrap(), "2024-03-15");
		assert!(parse_day("March 2024").is_err());
		assert!(parse_day("2024-3-15").is_err());
		assert_eq!(
			parse_line(" Ada Kernel ", "name", NAME_MAX).unwrap(),
			"Ada Kernel"
		);
		assert!(parse_line("", "name", NAME_MAX).is_err());
		assert!(parse_line("two\nlines", "name", NAME_MAX).is_err());
	}

	#[sqlx::test]
	async fn an_entity_is_added_from_a_kept_source_and_asked_for_by_an_alias(
		pool: SqlitePool,
	) {
		let store = app(pool);
		let source = keep(&store, "registry").await;

		let out = added(
			&store,
			"person",
			"Ada Kernel",
			&format!("[S{source}]"),
			&["A. Kernel"],
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.starts_with("dossier_add: #1 person Ada Kernel · from [S1] · asked "),
			"{out}"
		);
		assert!(out.contains("aliases: A. Kernel\n"), "{out}");
		assert!(
			out.ends_with(
				"a person is added only from a stored public source — a register, a filing, an \
				 indictment, a news report — never inferred.\n"
			),
			"{out}"
		);

		// The same name is not kept twice, and the answer says what is already there.
		let refused = added(&store, "person", "ada kernel", "[S1]", &[])
			.await
			.expect_err("kept twice");
		assert!(
			refused
				.to_string()
				.contains("ada kernel is already kept as #1 person Ada Kernel from [S1]"),
			"{refused}"
		);

		// An alias another entity holds is refused, whoever holds it.
		added(&store, "organisation", "Kernel Systems", "[S1]", &[])
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let refused = added(&store, "person", "Bob Cipher", "[S1]", &["ada kernel"])
			.await
			.expect_err("alias held");
		assert!(
			refused
				.to_string()
				.contains("ada kernel is already kept as #1 person Ada Kernel"),
			"{refused}"
		);

		// By alias it is found. A name two entities hold is asked about, not guessed: the store
		// alone allows one, as when a row was written by another hand, and the tool asks.
		let found = resolve_entity(&store, "a. kernel", "dossier_add")
			.await
			.unwrap();
		assert_eq!(found.entity.name, "Ada Kernel");
		assert_eq!(found.aliases, vec!["A. Kernel".to_string()]);
		store
			.dossier_add_entity("person", "Ada Kernel II", "", 1, "2026-12-06T02:03:00Z")
			.await
			.unwrap();
		store.dossier_add_alias(3, "A. Kernel").await.unwrap();
		let ambiguous = resolve_entity(&store, "a. kernel", "dossier_add")
			.await
			.expect_err("two entities");
		assert!(
			ambiguous
				.to_string()
				.contains("is kept by more than one entity: #1 person Ada Kernel and #3"),
			"{ambiguous}"
		);
		let unknown = resolve_entity(&store, "Nobody Noboda", "dossier_add")
			.await
			.expect_err("not kept");
		assert!(
			unknown.to_string().contains(
				"no entity named \"Nobody Noboda\" is kept in the dossier. Add it with \
				 dossier_add"
			),
			"{unknown}"
		);
		let close = resolve_entity(&store, "Kernel", "dossier_add")
			.await
			.expect_err("worded like a kept name");
		assert!(
			close.to_string().contains("#1 Ada Kernel (person)")
				&& close
					.to_string()
					.contains("#2 Kernel Systems (organisation)"),
			"{close}"
		);
	}

	#[sqlx::test]
	async fn a_relation_is_kept_with_its_source_and_a_query_answers_newest_first(
		pool: SqlitePool,
	) {
		let store = app(pool);
		let filing = keep(&store, "filing").await;
		let news = keep(&store, "news").await;
		added(&store, "person", "Ada Kernel", &format!("[S{filing}]"), &[])
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		added(
			&store,
			"organisation",
			"Kernel Systems",
			&format!("[S{filing}]"),
			&["K Systems"],
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));

		let said = dossier_link_in(
			&DossierLinkArgs {
				from: "Ada Kernel".to_string(),
				to: "K Systems".to_string(),
				verb: "owns".to_string(),
				source: format!("[S{news}]"),
				as_of: Some("2019-06-01".to_string()),
				note: None,
			},
			Some(store_arc(&store)),
			"2026-12-06T02:03:00Z",
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			said.starts_with(
				"dossier_link: #1 Ada Kernel -owns-> #2 Kernel Systems · from [S2] · kept as #1 \
				 · asked "
			) && said.contains("as of 2019-06-01\n"),
			"{said}"
		);
		assert!(
			said.ends_with(
				"Every relation here is one a kept source states, with its citation; nothing is \
				 linked on resemblance.\n"
			),
			"{said}"
		);

		// The same relation from the same source is one row, and the answer says so.
		let again = dossier_link_in(
			&DossierLinkArgs {
				from: "Ada Kernel".to_string(),
				to: "Kernel Systems".to_string(),
				verb: "owns".to_string(),
				source: format!("S{news}"),
				as_of: None,
				note: None,
			},
			Some(store_arc(&store)),
			"2026-12-06T02:04:00Z",
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			again.contains("is kept already as #1, stated by [S2]"),
			"{again}"
		);

		// A second source that states it keeps its own row, dated by the day it was kept.
		let register = keep(&store, "register").await;
		linked(
			&store,
			"Ada Kernel",
			"Kernel Systems",
			"owns",
			&format!("[S{register}]"),
		)
		.await;

		// A query by alias walks the links, and the relations come newest first.
		let asked = DossierQueryArgs {
			name: "K Systems".to_string(),
			depth: 1,
		};
		let out = dossier_query_in(&asked, Some(store_arc(&store)), "2026-12-06T02:06:00Z")
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert!(
			lines[0].starts_with(
				"dossier_query: #2 organisation Kernel Systems · 1 other entity(s) within 1 \
				 link(s), 1 walked · 2 relation(s), newest first · asked "
			),
			"{}",
			lines[0]
		);
		assert!(
			lines[1].contains("from [S1]") && lines[1].contains("also: K Systems"),
			"{}",
			lines[1]
		);
		assert_eq!(
			lines[3],
			"#1 Ada Kernel -owns-> #2 Kernel Systems · 2026-12-01 · [S3]"
		);
		assert_eq!(
			lines[4],
			"#1 Ada Kernel -owns-> #2 Kernel Systems · 2019-06-01 · [S2]"
		);
		assert_eq!(lines[5], "the sources that spoke:");
		assert!(
			lines[6].starts_with("[S1] filing · https://a.test/filing"),
			"{}",
			lines[6]
		);
		assert!(
			out.ends_with(
				"This is what the kept sources say: a missing link means none was kept, and the \
				 dossier names no suspect.\n"
			),
			"{out}"
		);

		// A citation of nothing is refused before anything is linked, and so is an unknown name.
		let refused = dossier_link_in(
			&DossierLinkArgs {
				from: "Ada Kernel".to_string(),
				to: "K Systems".to_string(),
				verb: "based_in".to_string(),
				source: "[S99]".to_string(),
				as_of: None,
				note: None,
			},
			Some(store_arc(&store)),
			"2026-12-06T02:07:00Z",
		)
		.await
		.expect_err("no such source");
		assert!(
			refused
				.to_string()
				.contains("no kept source is numbered 99"),
			"{refused}"
		);
		let refused = dossier_link_in(
			&DossierLinkArgs {
				from: "Ada Kernel".to_string(),
				to: "Nobody".to_string(),
				verb: "met".to_string(),
				source: format!("[S{filing}]"),
				as_of: None,
				note: None,
			},
			Some(store_arc(&store)),
			"2026-12-06T02:08:00Z",
		)
		.await
		.expect_err("no such entity");
		assert!(
			refused
				.to_string()
				.contains("no entity named \"Nobody\" is kept in the dossier"),
			"{refused}"
		);
		let refused = dossier_link_in(
			&DossierLinkArgs {
				from: "Ada Kernel".to_string(),
				to: "Ada Kernel".to_string(),
				verb: "met".to_string(),
				source: format!("[S{filing}]"),
				as_of: None,
				note: None,
			},
			Some(store_arc(&store)),
			"2026-12-06T02:09:00Z",
		)
		.await
		.expect_err("one entity");
		assert!(
			refused
				.to_string()
				.contains("a relation needs two different entities"),
			"{refused}"
		);
	}

	#[sqlx::test]
	async fn a_query_walks_as_many_links_as_it_is_given_and_no_more(pool: SqlitePool) {
		let store = app(pool);
		let source = keep(&store, "report").await;
		for (kind, name) in [
			("person", "Ada Kernel"),
			("organisation", "Kernel Systems"),
			("vessel", "Slow Grain"),
			("place", "Port Bluff"),
			("place", "Deep Harbour"),
		] {
			added(&store, kind, name, &format!("[S{source}]"), &[])
				.await
				.unwrap_or_else(|error| panic!("{error}"));
		}
		for (from, to, verb) in [
			("Ada Kernel", "Kernel Systems", "owns"),
			("Kernel Systems", "Slow Grain", "operates"),
			("Slow Grain", "Port Bluff", "loads_at"),
			("Port Bluff", "Deep Harbour", "docks_at"),
		] {
			linked(&store, from, to, verb, &format!("[S{source}]")).await;
		}

		let start = resolve_entity(&store, "Ada Kernel", "dossier_add")
			.await
			.unwrap();
		let one = store.dossier_neighbourhood(start.clone(), 1).await.unwrap();
		assert_eq!(one.depth_reached, 1);
		assert_eq!(one.others.len(), 1);
		assert_eq!(one.relations.len(), 1);
		let two = store.dossier_neighbourhood(start.clone(), 2).await.unwrap();
		assert_eq!(two.depth_reached, 2);
		assert_eq!(two.others.len(), 2);
		assert_eq!(two.relations.len(), 2, "the far relations stay out");
		// The port's own harbour is three links away; the relation beyond it is not among the
		// neighbourhood, whose ends would not all be in it.
		let three = store.dossier_neighbourhood(start, 3).await.unwrap();
		assert_eq!(three.others.len(), 3);
		assert_eq!(three.relations.len(), 3);
	}

	#[sqlx::test]
	async fn an_entity_leaves_only_with_its_source_number_and_the_removal_says_what_was_linked(
		pool: SqlitePool,
	) {
		let store = app(pool);
		let filing = keep(&store, "filing").await;
		let news = keep(&store, "news").await;
		added(
			&store,
			"person",
			"Ada Kernel",
			&format!("[S{filing}]"),
			&["A. Kernel"],
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		added(
			&store,
			"organisation",
			"Kernel Systems",
			&format!("[S{news}]"),
			&[],
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		dossier_link_in(
			&DossierLinkArgs {
				from: "Ada Kernel".to_string(),
				to: "Kernel Systems".to_string(),
				verb: "owns".to_string(),
				source: format!("[S{news}]"),
				as_of: Some("2019-06-01".to_string()),
				note: None,
			},
			Some(store_arc(&store)),
			"2026-12-06T02:03:00Z",
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));

		let held = store.dossier_holder("Ada Kernel").await.unwrap().unwrap();
		// Another source's number in hand removes nothing.
		let refused = store
			.dossier_remove_checked(held.entity.id, news)
			.await
			.expect_err("the wrong number");
		assert!(
			refused.contains(
				"leaves only with the number of the source it was added from, in hand: it was \
				 added from [S1], and [S2] names another source. Nothing was removed"
			),
			"{refused}"
		);
		assert!(store.dossier_holder("Ada Kernel").await.unwrap().is_some());

		let gone = store
			.dossier_remove_checked(held.entity.id, filing)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			gone.starts_with("dossier_remove: #1 person Ada Kernel removed · kept from [S1]"),
			"{gone}"
		);
		assert!(gone.contains("also removed: the alias A. Kernel"), "{gone}");
		assert!(
			gone.contains("what was linked to it, 1 relation(s), newest first:")
				&& gone
					.contains("#1 Ada Kernel -owns-> #2 Kernel Systems · 2019-06-01 · [S2]"),
			"{gone}"
		);
		assert!(store.dossier_holder("Ada Kernel").await.unwrap().is_none());
		assert!(store.dossier_holder("A. Kernel").await.unwrap().is_none());
		// The relation went with the entity, and the far end stays.
		let rest = store
			.dossier_holder("Kernel Systems")
			.await
			.unwrap()
			.unwrap();
		assert_eq!(
			store.dossier_touching(rest.entity.id).await.unwrap().len(),
			0
		);
	}

	#[tokio::test]
	async fn with_no_file_open_a_tool_answers_in_one_sentence() {
		let said = dossier_add_in(
			&DossierAddArgs {
				kind: "person".to_string(),
				name: "Ada Kernel".to_string(),
				source: "[S1]".to_string(),
				aliases: None,
				note: None,
			},
			None,
			"2026-12-06T02:03:00Z",
		)
		.await
		.expect_err("no file");
		assert!(
			said.to_string().starts_with(
				"dossier_add kept nothing: the memory file is not open in this run"
			),
			"{said}"
		);
		let said = dossier_link_in(&DossierLinkArgs::default(), None, "2026-12-06T02:03:00Z")
			.await
			.expect_err("no file");
		assert!(
			said.to_string()
				.starts_with("dossier_link linked nothing: the memory file is not open"),
			"{said}"
		);
		let said = dossier_query_in(
			&DossierQueryArgs {
				name: "Ada Kernel".to_string(),
				depth: 1,
			},
			None,
			"2026-12-06T02:03:00Z",
		)
		.await
		.expect_err("no file");
		assert!(
			said.to_string()
				.starts_with("dossier_query answered nothing: the memory file is not open"),
			"{said}"
		);
	}

	#[sqlx::test]
	async fn a_query_asked_for_more_links_than_the_ceiling_takes_is_refused(pool: SqlitePool) {
		let store = app(pool);
		let said = dossier_query_in(
			&DossierQueryArgs {
				name: "Ada Kernel".to_string(),
				depth: 5,
			},
			Some(store_arc(&store)),
			"2026-12-06T02:03:00Z",
		)
		.await
		.expect_err("too deep");
		assert!(said.to_string().contains("depth is 1..=4, not 5"), "{said}");
		let said = dossier_query_in(
			&DossierQueryArgs {
				name: "Ada Kernel".to_string(),
				depth: 0,
			},
			Some(store_arc(&store)),
			"2026-12-06T02:03:00Z",
		)
		.await
		.expect_err("no depth");
		assert!(said.to_string().contains("depth is 1..=4, not 0"), "{said}");
	}
}
