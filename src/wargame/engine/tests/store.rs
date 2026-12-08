use super::*;

#[sqlx::test(migrations = "crates/memory/migrations")]
async fn the_after_action_leaf_writes_the_analysis_and_the_indicators(pool: SqlitePool) {
	let store = store_on(pool);
	let scenario = scenario();
	let sides: Vec<NewSide<'_>> = scenario
		.sides
		.iter()
		.map(|side| NewSide {
			side_id: &side.id,
			name: &side.name,
			objective: &side.objective,
			can: &side.can,
			cannot: &side.cannot,
			private_brief: &side.private_brief,
			model: "",
			label: &side.id,
		})
		.collect();
	let game_id = store
		.start_game(
			&NewGame {
				slug: "test",
				title: &scenario.title,
				situation: &scenario.situation,
				turns: scenario.turns,
				max_cost_usd: 1.0,
			},
			&sides,
		)
		.await
		.expect("the game's row");
	let play_id = store
		.add_move(&NewMove {
			game_id,
			turn: 1,
			side_id: "blue",
			intent: "Hold the flight.",
			argument: "The givens give four hours.",
			action: "The flight launches.",
		})
		.await
		.expect("a move");
	let _ = store
		.rule_move(play_id, RulingWord::Ok, "stands")
		.await
		.expect("ruled");
	let game = store
		.game_by_id(game_id)
		.await
		.expect("read")
		.expect("there");
	let slot = AnalysisSlot::default();
	let fake = Fake {
		script: Mutex::new(BTreeMap::new()),
		cost_per_side: 0.0,
		tokens_per_side: 0,
		cached_per_side: 0,
		analysis: Some(WriteAnalysisArgs {
			decision_points: vec!["Where the flight went first.".into()],
			broken_assumptions: vec!["blue: the flight could be two places.".into()],
			indicators: vec![
				"blue: the flight's hours (patrol aircraft hours)".into(),
				"red: an observation without a query".into(),
			],
		}),
	};
	let (analysis, _spend) =
		run_after_action(Arc::clone(&store), &game, slot.clone(), &fake, None, None)
			.await
			.expect("written");
	assert_eq!(analysis.decision_points.len(), 1);
	assert_eq!(analysis.indicators.len(), 2);
	let stored = store
		.game_by_id(game_id)
		.await
		.expect("read")
		.expect("there");
	assert!(
		stored.analysis.contains("Decision points"),
		"{}",
		stored.analysis
	);
	assert!(stored.analysis.contains("blue"), "{}", stored.analysis);
	let for_watch = store.indicators_for_watch(game_id).await.expect("read");
	assert_eq!(for_watch.len(), 1, "only the indicator with a query");
	assert_eq!(for_watch[0].query, "patrol aircraft hours");
	assert_eq!(
		store.game_moves(game_id).await.expect("read")[0].outcome,
		"ok"
	);
}

/// A whole game on the memory file: the machine closes the row, the after-action leaf writes
/// the analysis, each queryable indicator becomes one search watch named for the game, and the
/// log carries all of it. The log's file is the test's own and is removed.
#[sqlx::test(migrations = "crates/memory/migrations")]
async fn a_whole_game_on_the_store_runs_the_after_action_makes_watches_and_writes_the_log(
	pool: SqlitePool,
) {
	let store = store_on(pool);
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let mut fake = Fake::game(script_two_turns());
	fake.analysis = Some(WriteAnalysisArgs {
		decision_points: vec!["Where the flight went first.".into()],
		broken_assumptions: vec!["blue: the flight could be two places.".into()],
		indicators: vec![
			"blue: the flight's hours (patrol aircraft hours)".into(),
			"red: an observation without a query".into(),
		],
	});
	play(
		seed(scenario()),
		Some(Arc::clone(&store)),
		fake,
		rulings_all(&[1, 2, 3, 4]),
		events,
	)
	.await
	.expect("played");
	// The start named the game's row; the close says what became of the game's indicators.
	let walked = seen_events(seen);
	let started = walked.first().expect("the game started").clone();
	let GameEvent::Started {
		game_id: Some(game_id),
		..
	} = started
	else {
		panic!("the start names the game's row: {:?}", walked.first());
	};
	let finished = walked.last().expect("the close").clone();
	let GameEvent::Finished {
		turns_played,
		cost_usd,
		written_to,
		watches,
		..
	} = finished
	else {
		panic!("the last event is the close: {:?}", walked.last());
	};
	assert_eq!(turns_played, 2);
	assert!((cost_usd - 0.4).abs() < 1e-9, "{cost_usd}");
	// The log was written, with the analysis in it and the moves ruled; the test leaves no file.
	let path = written_to.expect("the log's file");
	let written = std::fs::read_to_string(&path).expect("the log is readable");
	assert!(written.contains("# The Test Strait"), "{written}");
	assert!(written.contains("Decision points"), "{written}");
	assert!(written.contains("ok — stands on the givens"), "{written}");
	let _ = std::fs::remove_file(&path);
	assert_eq!(watches, 1, "one indicator carries a query");
	// The row is closed, the analysis is in it, and the watch is a search watch.
	let row = store
		.game_by_id(game_id)
		.await
		.expect("read")
		.expect("there");
	assert_eq!(row.stop_reason, "played out");
	assert!(row.analysis.contains("Decision points"), "{}", row.analysis);
	let for_watch = store.indicators_for_watch(game_id).await.expect("read");
	assert_eq!(for_watch.len(), 1);
	let named = store
		.watch_named(&format!("test #{game_id}: the flight's hours"))
		.await
		.expect("read");
	assert_eq!(
		named.expect("the watch exists").kind,
		crate::memory::WatchKind::Search
	);
}

/// What the game's runs spend is recorded as it plays, so an end can close a game honestly at
/// the figure the machine itself wrote.
#[tokio::test]
async fn the_runs_spending_is_recorded_as_the_game_plays() {
	let game_seed = seed(scenario());
	let ledger = game_seed.ledger.clone();
	let (events, _kept) = mpsc::unbounded_channel::<GameEvent>();
	play(
		game_seed,
		None,
		Fake::game(script_two_turns()),
		rulings_all(&[1, 2, 101, 102]),
		events,
	)
	.await
	.expect("played");
	let recorded = ledger.figures();
	assert!(
		(recorded.cost_usd - 0.4).abs() < 1e-9,
		"the machine wrote what its runs spent: {recorded:?}"
	);
}

/// A game that stops at its cap leaves nothing for the after-action, and says so rather than
/// spending past the cap to write one.
#[sqlx::test(migrations = "crates/memory/migrations")]
async fn a_game_that_stops_at_its_cap_runs_no_after_action(pool: SqlitePool) {
	let store = store_on(pool);
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let mut capped = seed(scenario());
	capped.max_cost_usd = 0.2;
	let mut fake = Fake::game(script_two_turns());
	fake.analysis = Some(WriteAnalysisArgs {
		decision_points: vec!["Where the flight went first.".into()],
		broken_assumptions: vec![],
		indicators: vec![],
	});
	play(
		capped,
		Some(Arc::clone(&store)),
		fake,
		rulings_all(&[1, 2, 3, 4]),
		events,
	)
	.await
	.expect("played");
	let walked = seen_events(seen);
	let GameEvent::Finished {
		reason,
		note,
		cost_usd,
		..
	} = walked.last().expect("the close").clone()
	else {
		panic!("the last event is the close: {:?}", walked.last());
	};
	assert!(reason.starts_with("cost cap:"), "{reason}");
	assert!(
		note.contains("the cap left nothing for the after-action"),
		"{note}"
	);
	assert!((cost_usd - 0.2).abs() < 1e-9, "the cap held: {cost_usd}");
}

/// A game that stops at its token cap leaves nothing for the after-action, and says so rather
/// than reading past the cap to write one.
#[sqlx::test(migrations = "crates/memory/migrations")]
async fn a_game_that_stops_at_its_token_cap_runs_no_after_action(pool: SqlitePool) {
	let store = store_on(pool);
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let mut capped = seed(scenario());
	capped.max_tokens = Some(10_000);
	let mut fake = Fake::game(script_two_turns());
	fake.tokens_per_side = 6_000;
	fake.analysis = Some(WriteAnalysisArgs {
		decision_points: vec!["Where the flight went first.".into()],
		broken_assumptions: vec![],
		indicators: vec![],
	});
	play(
		capped,
		Some(Arc::clone(&store)),
		fake,
		rulings_all(&[1, 2, 3, 4]),
		events,
	)
	.await
	.expect("played");
	let walked = seen_events(seen);
	let GameEvent::Finished {
		reason,
		note,
		tokens_used,
		..
	} = walked.last().expect("the close").clone()
	else {
		panic!("the last event is the close: {:?}", walked.last());
	};
	assert!(reason.starts_with("token cap:"), "{reason}");
	assert!(
		note.contains("the token cap left nothing for the after-action"),
		"{note}"
	);
	assert_eq!(tokens_used, 12_000);
}
