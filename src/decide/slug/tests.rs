use super::*;

#[test]
fn a_question_folds_to_its_letters_and_nothing_that_names_a_path() {
	assert_eq!(
		draft("Build the fixture, or buy one?"),
		"build-the-fixture-or-buy-one"
	);
	assert_eq!(draft("  ---  "), "decision");
	assert_eq!(draft(""), "decision");
	assert_eq!(
		draft("build/../etc/passwd"),
		"build-etc-passwd",
		"every run of what is not a letter folds to one hyphen, and no dot survives"
	);
	assert_eq!(draft("Ω ω 123"), "123");
	let long = draft(
		"A very long question about whether we should build the test fixture ourselves or buy one from the vendor down the street",
	);
	assert!(long.chars().count() <= MOST_CHARS, "{long}");
	assert!(!long.ends_with('-'), "{long}");
}

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn a_slug_taken_once_is_made_unique_again(pool: sqlx::SqlitePool) {
	let store = Store::on(pool, "/work/app");
	store
		.decide_open("one?", "build-or-buy", &["a".to_string(), "b".to_string()])
		.await
		.unwrap();
	assert_eq!(
		unique(&store, "Build, or BUY!").await.unwrap(),
		"build-or-buy-2",
		"a different question that folds to the same words takes the next name"
	);
	store
		.decide_open(
			"two?",
			"build-or-buy-2",
			&["a".to_string(), "b".to_string()],
		)
		.await
		.unwrap();
	assert_eq!(
		unique(&store, "build or buy").await.unwrap(),
		"build-or-buy-3"
	);
}
