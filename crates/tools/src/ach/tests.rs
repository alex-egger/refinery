//! Tests for the ach tool: the scoring arithmetic, the laid-out grid, and the four
//! actions, each answered straight from a store of its own.

use rig::tool::ToolExecutionError;
use std::sync::Arc;

use sqlx::SqlitePool;

use super::actions::citation;
use super::render::TOTAL_ROW;
use super::score::{cells_that_overturn, flat_rows, rows_that_change_the_leader, scored};
use super::*;
use refinery_memory::{NewSource, Origin, Store, TAKEN, Unit, reset_for_tests};

fn app(pool: SqlitePool) -> Store {
	Store::on(pool, "/work/app")
}

async fn keep(store: &Store, title: &str) -> i64 {
	store
		.put(&NewSource {
			url: &format!("https://a.test/{title}"),
			final_url: &format!("https://a.test/{title}"),
			origin: Origin::Web,
			published_at: "",
			path: "",
			title,
			content_type: "text/html",
			sha256: "0000".to_string(),
			status: 200,
			bytes: 100,
			units: vec![Unit {
				label: "block 1".to_string(),
				text: "what the page says".to_string(),
			}],
		})
		.await
		.unwrap()
}

fn args(action: &str) -> AchArgs {
	AchArgs {
		action: action.to_string(),
		..Default::default()
	}
}

fn says<T: std::fmt::Debug>(result: Result<T, ToolExecutionError>) -> String {
	match result {
		Ok(found) => panic!("the call was followed: {found:?}"),
		Err(error) => error.to_string(),
	}
}

#[test]
fn a_small_matrix_is_scored_by_its_inconsistencies_and_the_fewest_lead() {
	let first = scored(&[vec![2, 0, -2], vec![1, -1, 0], vec![0, 0, 0]], 3);
	assert_eq!(first.totals, vec![3, 0, 0], "only the positives count");
	assert_eq!(first.leader, 1, "the first of the lowest totals leads");
	assert!(first.tied, "the lowest total is shared");
	let alone = scored(&[vec![0, 2], vec![1, 1]], 2);
	assert_eq!(alone.totals, vec![1, 3]);
	assert_eq!((alone.leader, alone.tied), (0, false));
}

#[test]
fn the_row_and_the_cell_that_change_the_leader_are_found_and_the_flat_rows_with_them() {
	// H2 leads: 3 against H1's 4. The first row is flat, the third is the one that holds the
	// race close, and a single very-consistent rating on the second row hands H1 the lead.
	let cells = vec![vec![2, 2], vec![2, 0], vec![0, 1]];
	assert_eq!(scored(&cells, 2).leader, 1);
	assert_eq!(rows_that_change_the_leader(&cells), vec![(1, 0)]);
	assert_eq!(flat_rows(&cells), vec![0]);
	let overturning = cells_that_overturn(&cells);
	assert!(
		overturning.contains(&(1, 0, -2, 0)),
		"E2×H1 at -2 hands H1 the lead: {overturning:?}"
	);
	// A wide gap is not closed by one cell: H2 sits five rows deep at +2, and no single
	// rating pulls it under H1's total.
	assert!(
		cells_that_overturn(&[vec![0, 2], vec![0, 2], vec![0, 2], vec![0, 2], vec![0, 2]])
			.is_empty()
	);
}

#[test]
fn a_citation_is_read_and_one_that_is_not_one_is_not() {
	assert_eq!(citation(Some("[S12]")), Some(12));
	assert_eq!(citation(Some("S12")), Some(12));
	assert_eq!(citation(Some(" 12 ")), Some(12));
	assert_eq!(citation(Some("[s3]")), Some(3));
	assert_eq!(citation(Some("[S12, S13]")), None);
	assert_eq!(citation(Some("twelve")), None);
	assert_eq!(citation(Some("")), None);
	assert_eq!(citation(None), None);
}

#[sqlx::test(migrator = "refinery_memory::MIGRATOR")]
async fn a_matrix_is_opened_evidence_added_rated_and_shown_with_its_totals(pool: SqlitePool) {
	let store = Arc::new(app(pool));
	let snapshot = keep(&store, "Rail movement").await;
	let open = AchArgs {
		question: Some("Is the exercise a prelude?".to_string()),
		hypotheses: Some(vec![
			"a drill".to_string(),
			"a probe".to_string(),
			"signalling".to_string(),
		]),
		..args("open")
	};
	let opened = ach_in(&open, By::Model, Some(Arc::clone(&store)))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		opened.starts_with(
			"ach: matrix #1 opened · \"Is the exercise a prelude?\" · 3 hypotheses · opened "
		),
		"{opened}"
	);
	assert!(opened.contains("  H1 a drill\n"), "{opened}");
	assert!(
		opened.contains("the numbers never call a hypothesis true"),
		"{opened}"
	);

	let evidence = AchArgs {
		matrix: Some(1),
		text: Some("two battalions at the railhead".to_string()),
		source: Some(format!("[S{snapshot}]")),
		..args("evidence")
	};
	let added = ach_in(&evidence, By::Model, Some(Arc::clone(&store)))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		added.contains(&format!(
			"ach: matrix #1 evidence E1 · \"two battalions at the railhead\" · [S{snapshot}] \
			 Rail movement · https://a.test/Rail movement · web · fetched "
		)),
		"{added}"
	);

	let rate = AchArgs {
		matrix: Some(1),
		evidence: Some(1),
		hypothesis: Some(1),
		score: Some(2),
		note: Some("tracks point their way".to_string()),
		..args("rate")
	};
	assert_eq!(
		ach_in(&rate, By::Model, Some(store.clone()))
			.await
			.unwrap_or_else(|error| panic!("{error}")),
		"ach: matrix #1 E1×H1 rated +2 (very inconsistent) · set by the model · \"tracks \
		 point their way\" · a rating is a judgement written down to be argued with, not a \
		 verdict; show totals the matrix\n"
	);
	// Another cell of the first row, so that a single hypothesis leads on the fewest
	// inconsistencies.
	let rated = AchArgs {
		matrix: Some(1),
		evidence: Some(1),
		hypothesis: Some(3),
		score: Some(1),
		..args("rate")
	};
	ach_in(&rated, By::Model, Some(store.clone()))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let second_row = AchArgs {
		matrix: Some(1),
		text: Some("leave cancelled over the exercise window".to_string()),
		source: Some(format!("[S{snapshot}]")),
		..args("evidence")
	};
	ach_in(&second_row, By::Model, Some(store.clone()))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let rated = AchArgs {
		matrix: Some(1),
		evidence: Some(2),
		hypothesis: Some(2),
		score: Some(-1),
		note: Some("a drill would not close the leave".to_string()),
		..args("rate")
	};
	ach_in(&rated, By::Model, Some(store.clone()))
		.await
		.unwrap_or_else(|error| panic!("{error}"));

	let shown = ach_in(&args("show"), By::Model, Some(store.clone()))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		shown.contains(
			"ach: matrix #1 · \"Is the exercise a prelude?\" · 3 hypotheses · 2 evidence \
			 rows · shown "
		),
		"{shown}"
	);
	let lines: Vec<&str> = shown.lines().collect();
	assert!(
		lines[2].contains("H1 a drill") && lines[2].contains("H3 signalling"),
		"the columns are named: {lines:?}"
	);
	let first_row = lines
		.iter()
		.find(|line| line.starts_with("E1 [S1] two battalions"))
		.unwrap_or_else(|| panic!("the evidence row is drawn: {shown}"));
	assert!(
		first_row.contains("+2") && first_row.contains("·"),
		"{first_row}"
	);
	let second = lines
		.iter()
		.find(|line| line.starts_with("E2 [S1] leave cancelled"))
		.unwrap_or_else(|| panic!("the second row is drawn: {shown}"));
	assert!(second.contains("-1"), "{second}");
	assert!(
		lines.iter().any(|line| line.starts_with(TOTAL_ROW)),
		"the totals row is drawn: {shown}"
	);
	assert!(
		shown.contains("inconsistency totals, the lowest first: H2 0 (leads) · H3 1 · H1 2"),
		"{shown}"
	);
	assert!(
		shown.contains("3 cells unrated; they count as 0, neutral"),
		"{shown}"
	);
	assert!(
		shown.contains("leaving out E1 would make H1 lead"),
		"{shown}"
	);
	assert!(
		shown.contains("one cell would overturn the leader:"),
		"{shown}"
	);
	assert!(
		shown.contains("no hypothesis is ever called true"),
		"{shown}"
	);
}

#[sqlx::test(migrator = "refinery_memory::MIGRATOR")]
async fn an_evidence_row_is_not_written_without_a_stored_source(pool: SqlitePool) {
	let store = Arc::new(app(pool));
	let open = AchArgs {
		question: Some("Which flank is thin?".to_string()),
		hypotheses: Some(vec!["north".to_string(), "south".to_string()]),
		..args("open")
	};
	ach_in(&open, By::Model, Some(Arc::clone(&store)))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let row = |source: Option<&str>| AchArgs {
		matrix: Some(1),
		text: Some("what the page says".to_string()),
		source: source.map(str::to_string),
		..args("evidence")
	};
	assert_eq!(
		says(ach_in(&row(Some("[S7]")), By::Model, Some(store.clone())).await),
		"[S7] is not a stored source",
		"the citation check's sentence for a dangling one"
	);
	assert!(
		says(ach_in(&row(Some("S1 and S2")), By::Model, Some(store.clone())).await)
			.contains("source is one citation, as [S12], not \"S1 and S2\"")
	);
	assert!(
		says(ach_in(&row(None), By::Model, Some(store.clone())).await)
			.contains("evidence needs the `source`")
	);
	assert_eq!(
		store.ach_matrix(1).await.unwrap().unwrap().evidence.len(),
		0,
		"no row is written without one"
	);
	// The row that is written names the source it stands on.
	let snapshot = keep(&store, "The release").await;
	let added = ach_in(
		&row(Some(&format!("[S{snapshot}]"))),
		By::Model,
		Some(Arc::clone(&store)),
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		added.contains(&format!("[S{snapshot}] The release")),
		"{added}"
	);
}

#[sqlx::test(migrator = "refinery_memory::MIGRATOR")]
async fn a_call_that_cannot_be_followed_says_so_before_anything_is_kept(pool: SqlitePool) {
	let store = Arc::new(app(pool));
	let open = AchArgs {
		question: Some("Which side gives in first?".to_string()),
		hypotheses: Some(vec!["red".to_string(), "blue".to_string()]),
		..args("open")
	};
	ach_in(&open, By::Model, Some(Arc::clone(&store)))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	// One real row, so that a call for a column that is not there can be told from a call
	// for a row that is not.
	let snapshot = keep(&store, "A briefing").await;
	let evidence = AchArgs {
		matrix: Some(1),
		text: Some("what the page says".to_string()),
		source: Some(format!("[S{snapshot}]")),
		..args("evidence")
	};
	ach_in(&evidence, By::Model, Some(Arc::clone(&store)))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let rate = |evidence: Option<i64>, hypothesis: Option<i64>, score: Option<i64>| AchArgs {
		matrix: Some(1),
		evidence,
		hypothesis,
		score,
		..args("rate")
	};
	for (call, wanted) in [
		(
			args("mix"),
			"action is open, evidence, rate or show, not \"mix\"",
		),
		(args("open"), "open needs the `question`"),
		(
			AchArgs {
				question: Some("Why?".to_string()),
				hypotheses: Some(vec!["one".to_string()]),
				..args("open")
			},
			"open takes two to eight hypotheses, not 1",
		),
		(
			AchArgs {
				question: Some("Why?".to_string()),
				hypotheses: Some(vec![
					"one".to_string(),
					"two".to_string(),
					"three".to_string(),
					"four".to_string(),
					"five".to_string(),
					"six".to_string(),
					"seven".to_string(),
					"eight".to_string(),
					"nine".to_string(),
				]),
				..args("open")
			},
			"open takes two to eight hypotheses, not 9",
		),
		(
			AchArgs {
				question: Some("Why?".to_string()),
				hypotheses: Some(vec!["one".to_string(), "  ".to_string()]),
				..args("open")
			},
			"open needs the `hypotheses`",
		),
		(args("evidence"), "evidence needs the `matrix`"),
		(
			AchArgs {
				matrix: Some(9),
				text: Some("what the page says".to_string()),
				source: Some("[S1]".to_string()),
				..args("evidence")
			},
			"there is no matrix #9 here",
		),
		(rate(None, Some(1), Some(1)), "rate needs the `evidence`"),
		(rate(Some(1), None, Some(1)), "rate needs the `hypothesis`"),
		(rate(Some(1), Some(1), None), "rate needs the `score`"),
		(
			rate(Some(1), Some(1), Some(3)),
			"score is -2 (very consistent) to 2 (very inconsistent), not 3",
		),
		(
			rate(Some(9), Some(1), Some(1)),
			"matrix #1 has no evidence row 9; show lists the rows",
		),
		(
			rate(Some(1), Some(9), Some(1)),
			"matrix #1 has no hypothesis 9; show names the columns",
		),
		(
			AchArgs {
				matrix: Some(9),
				..args("show")
			},
			"there is no matrix #9 here",
		),
	] {
		assert!(
			says(ach_in(&call, By::Model, Some(store.clone())).await).contains(wanted),
			"{wanted:?}"
		);
	}
}

#[sqlx::test(migrator = "refinery_memory::MIGRATOR")]
async fn the_analyst_s_override_is_written_down_and_show_says_it(pool: SqlitePool) {
	let store = Arc::new(app(pool));
	let open = AchArgs {
		question: Some("Is the convoy coming?".to_string()),
		hypotheses: Some(vec!["yes".to_string(), "no".to_string()]),
		..args("open")
	};
	ach_in(&open, By::Model, Some(Arc::clone(&store)))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let snapshot = keep(&store, "Recon photo").await;
	let evidence = AchArgs {
		matrix: Some(1),
		text: Some("tracks at the ford".to_string()),
		source: Some(format!("[S{snapshot}]")),
		..args("evidence")
	};
	ach_in(&evidence, By::Model, Some(Arc::clone(&store)))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let model_rate = AchArgs {
		matrix: Some(1),
		evidence: Some(1),
		hypothesis: Some(1),
		score: Some(1),
		note: Some("tracks point their way".to_string()),
		..args("rate")
	};
	ach_in(&model_rate, By::Model, Some(Arc::clone(&store)))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	// The same cell, judged otherwise by the analyst.
	let mut override_rate = model_rate.clone();
	override_rate.score = Some(-2);
	override_rate.note = Some("the tracks are last week's".to_string());
	let said = ach_in(&override_rate, By::User, Some(store.clone()))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		said.contains("E1×H1 rated -2 (very consistent) · set by you"),
		"{said}"
	);
	let shown = ach_in(&args("show"), By::Model, Some(store))
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		shown.contains("1 cell overridden by you (/ach rate)"),
		"{shown}"
	);
	assert!(
		shown.contains("inconsistency totals, the lowest first: H1 0 and H2 0 lead together"),
		"{shown}"
	);
}

#[sqlx::test(migrator = "refinery_memory::MIGRATOR")]
async fn a_show_with_no_matrix_says_how_one_is_started(pool: SqlitePool) {
	let store = Arc::new(app(pool));
	assert_eq!(
		ach_in(&args("show"), By::Model, Some(store))
			.await
			.unwrap_or_else(|error| panic!("{error}")),
		"ach: no matrix is open yet; action open starts one with a question and two to eight \
		 hypotheses\n"
	);
}

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "the test takes its turn with the one installed file"
)]
async fn with_no_file_open_the_tool_says_so_in_one_sentence() {
	// The reason is read from the run's one memory file, so the test takes the turn the tests
	// that open one take, and starts from no file.
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();
	assert_eq!(
		says(ach_in(&args("show"), By::Model, None).await),
		"ach: the memory file is not open in this run"
	);
	reset_for_tests();
}
