//! Tests for the dossier's tools, its shared checks and its store methods.

use std::sync::Arc;

use sqlx::SqlitePool;

use super::add::{DossierAddArgs, dossier_add_in};
use super::link::{DossierLinkArgs, dossier_link_in};
use super::query::{DossierQueryArgs, dossier_query_in};
use super::{
	NAME_MAX, Store, ToolExecutionError, cited_number, parse_day, parse_kind, parse_line,
	parse_verb, resolve_entity,
};
use crate::loop_v1::memory::{
	Origin, TAKEN, reset_for_tests,
	sources::{NewSource, Unit},
};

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
async fn an_entity_is_added_from_a_kept_source_and_asked_for_by_an_alias(pool: SqlitePool) {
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
			&& gone.contains("#1 Ada Kernel -owns-> #2 Kernel Systems · 2019-06-01 · [S2]"),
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
#[allow(
	clippy::await_holding_lock,
	reason = "the test takes its turn with the one installed file"
)]
async fn with_no_file_open_a_tool_answers_in_one_sentence() {
	// The reason is read from the run's one memory file, so the test takes the turn the tests
	// that open one take, and starts from no file.
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();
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
		said.to_string()
			.starts_with("dossier_add kept nothing: the memory file is not open in this run"),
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
	reset_for_tests();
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
