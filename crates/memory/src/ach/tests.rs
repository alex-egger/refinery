use sqlx::SqlitePool;

use super::*;

fn app(pool: SqlitePool) -> Store {
	Store::on(pool, "/work/app")
}

fn source<'a>(url: &'a str, title: &'a str) -> super::super::NewSource<'a> {
	super::super::NewSource {
		url,
		final_url: url,
		origin: super::super::Origin::Web,
		published_at: "",
		path: "",
		title,
		content_type: "text/html",
		sha256: "0000".to_string(),
		status: 200,
		bytes: 100,
		units: vec![super::super::Unit {
			label: "block 1".to_string(),
			text: "what the page says".to_string(),
		}],
	}
}

#[sqlx::test]
async fn a_matrix_is_kept_and_read_back_with_its_rows_cells_and_latest(pool: SqlitePool) {
	let store = app(pool);
	assert!(store.ach_latest().await.unwrap().is_none());
	assert!(store.ach_matrix(1).await.unwrap().is_none());

	let one = store
		.ach_open(
			"Is the exercise a prelude?",
			&["a drill".into(), "a probe".into()],
		)
		.await
		.unwrap();
	let two = store
		.ach_open(
			"Which route?",
			&["north".into(), "south".into(), "both".into()],
		)
		.await
		.unwrap();
	assert_eq!(store.ach_latest().await.unwrap(), Some(two));

	let snapshot = store
		.put(&source("https://a.test/rail", "Rail movement"))
		.await
		.unwrap();
	let row = store
		.ach_add_evidence(one, "two battalions at the railhead", snapshot)
		.await
		.unwrap();
	assert_eq!(row, 1);
	assert_eq!(
		store
			.ach_add_evidence(one, "leave cancelled", snapshot)
			.await
			.unwrap(),
		2
	);

	assert!(
		store
			.ach_set_rating(one, 1, 1, 2, "fits an exercise", "model")
			.await
			.unwrap()
	);
	// A row and a column the matrix does not have write nothing.
	assert!(
		!store
			.ach_set_rating(one, 1, 9, 0, "", "model")
			.await
			.unwrap()
	);
	assert!(
		!store
			.ach_set_rating(99, 1, 1, 0, "", "model")
			.await
			.unwrap()
	);

	let matrix = store.ach_matrix(one).await.unwrap().unwrap();
	assert_eq!(matrix.question, "Is the exercise a prelude?");
	assert_eq!(
		matrix
			.hypotheses
			.iter()
			.map(|h| (h.number, h.text.as_str()))
			.collect::<Vec<_>>(),
		vec![(1, "a drill"), (2, "a probe")]
	);
	assert_eq!(matrix.evidence.len(), 2);
	assert_eq!(
		matrix.evidence[0].source_title.as_deref(),
		Some("Rail movement")
	);
	assert_eq!(matrix.cells(), vec![vec![2, 0], vec![0, 0]]);
	assert!(matrix.rated(1) && !matrix.rated(2));
	assert_eq!(matrix.overridden(), 0);
	// The second matrix is untouched.
	assert_eq!(
		store.ach_matrix(two).await.unwrap().unwrap().cells(),
		Vec::<Vec<i64>>::new()
	);
}

#[sqlx::test]
async fn a_rating_is_overridden_in_place_with_who_set_it(pool: SqlitePool) {
	let store = app(pool);
	let matrix = store
		.ach_open("Which side breaks first?", &["red".into(), "blue".into()])
		.await
		.unwrap();
	store.ach_add_evidence(matrix, "a row", 1).await.unwrap();
	store
		.ach_set_rating(matrix, 1, 2, 1, "thin on that flank", "model")
		.await
		.unwrap();
	store
		.ach_set_rating(matrix, 1, 2, -2, "the release says otherwise", "user")
		.await
		.unwrap();
	let matrix = store.ach_matrix(matrix).await.unwrap().unwrap();
	assert_eq!(matrix.ratings.len(), 1, "overridden, not added");
	assert_eq!(matrix.ratings[0].score, -2);
	assert_eq!(matrix.ratings[0].by, "user");
	assert_eq!(matrix.cells(), vec![vec![0, -2]]);
	assert_eq!(matrix.overridden(), 1);
}

#[sqlx::test]
async fn an_evidence_row_outlives_the_snapshot_it_cites(pool: SqlitePool) {
	let store = app(pool);
	let matrix = store
		.ach_open("Is the claim true?", &["yes".into(), "no".into()])
		.await
		.unwrap();
	let snapshot = store
		.put(&source("https://a.test/old", "An old page"))
		.await
		.unwrap();
	store
		.ach_add_evidence(matrix, "a row that cites it", snapshot)
		.await
		.unwrap();
	// The cap can take the oldest source; the analysis keeps its row, and says the snapshot
	// is gone.
	sqlx::query("DELETE FROM sources")
		.execute(&store.pool)
		.await
		.unwrap();
	let matrix = store.ach_matrix(matrix).await.unwrap().unwrap();
	assert_eq!(matrix.evidence[0].source_id, snapshot);
	assert_eq!(matrix.evidence[0].source_title, None);
}
