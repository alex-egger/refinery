use super::*;

#[sqlx::test(migrations = "../memory/migrations")]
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
				model: "moonshotai/kimi-k3.1-pro",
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
#[sqlx::test(migrations = "../memory/migrations")]
async fn a_whole_game_on_the_store_runs_the_after_action_makes_watches_and_writes_the_log(
	pool: SqlitePool,
) {
	let store = store_on(pool);
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let seed = seed(scenario());
	let slug = seed.slug.clone();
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
		seed,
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
	// The same log as JSON, rendered from the store, carries the game, its sides and its moves.
	let json = crate::log::render_game_json(&store, &row)
		.await
		.expect("the JSON log");
	let value: serde_json::Value = serde_json::from_str(&json).expect("JSON that parses");
	assert_eq!(value["format"], "refinery.wargame.log");
	assert_eq!(value["game"]["id"], game_id);
	assert_eq!(value["game"]["status"], "finished");
	assert_eq!(
		value["sides"].as_array().map(Vec::len),
		Some(scenario().sides.len())
	);
	assert_eq!(
		value["moves"].as_array().map(Vec::len),
		Some(store.game_moves(game_id).await.expect("read").len())
	);
	assert_eq!(value["moves"][0]["outcome"], "ok");
	let for_watch = store.indicators_for_watch(game_id).await.expect("read");
	assert_eq!(for_watch.len(), 1);
	let named = store
		.watch_named(&format!("{slug} #{game_id}: the flight's hours"))
		.await
		.expect("read");
	assert_eq!(
		named.expect("the watch exists").kind,
		refinery_memory::WatchKind::Search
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
#[sqlx::test(migrations = "../memory/migrations")]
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
	remove_log(&walked);
}

/// A game that stops at its token cap leaves nothing for the after-action, and says so rather
/// than reading past the cap to write one.
#[sqlx::test(migrations = "../memory/migrations")]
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
	remove_log(&walked);
}

/// What each side's run was asked to run on, as the recorder keeps it.
type Asked = Arc<Mutex<Vec<(String, Option<ModelSpec>)>>>;

/// The fake behind a recorder: what each side's run was asked to run on is kept as it goes, so a
/// test can say which model answered which side.
struct Recorder {
	inner: Fake,
	asked: Asked,
}

impl SideRunner for Recorder {
	async fn run_side(&self, run: SideRun) -> SideOutcome {
		self.asked
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.push((run.label.to_string(), run.model.clone()));
		self.inner.run_side(run).await
	}
}

/// A scenario of two sides, each naming a model of its own.
fn two_model_scenario(blue: &str, red: &str) -> Scenario {
	crate::scenario::parse(&format!(
		"title = \"The Two-Model Strait\"\nturns = 1\nsituation = \"A strait and a convoy.\"\n\
		 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Move it.\"\ncan = \"Ships.\"\n\
		 cannot = \"No strikes.\"\nprivate = \"Yours alone.\"\nmodel = \"{blue}\"\n\
		 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\ncan = \"Guns.\"\n\
		 cannot = \"No mines.\"\nprivate = \"Red's own.\"\nmodel = \"{red}\"\n"
	))
	.expect("a valid scenario")
}

/// A game that names a model for each side runs each side on its own, and the rows say which
/// model answered which: the provider's id, not the alias the scenario wrote.
#[sqlx::test(migrations = "../memory/migrations")]
async fn a_side_that_names_a_model_runs_on_it_and_the_rows_say_which(pool: SqlitePool) {
	let store = store_on(pool);
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let seed = seed(two_model_scenario("cheap", "glm"));
	let slug = seed.slug.clone();
	let mut fake = Fake::game(BTreeMap::from([
		("blue".to_string(), vec![Some("Hold the flight.")]),
		("red".to_string(), vec![Some("Sweep the narrows.")]),
	]));
	fake.analysis = Some(WriteAnalysisArgs {
		decision_points: vec![],
		broken_assumptions: vec![],
		indicators: vec![],
	});
	let asked = Arc::new(Mutex::new(Vec::new()));
	let recorder = Recorder {
		inner: fake,
		asked: Arc::clone(&asked),
	};
	play(
		seed,
		Some(Arc::clone(&store)),
		recorder,
		rulings_all(&[1, 2]),
		events,
	)
	.await
	.expect("played");

	// Each side's run carried the model the scenario named for it; the leaves that name none
	// named none, and run on the game's own.
	{
		let asked = asked.lock().unwrap_or_else(|error| error.into_inner());
		assert_eq!(asked[0], ("blue".to_string(), Some(ModelSpec::Cheap)));
		assert_eq!(asked[1], ("red".to_string(), Some(ModelSpec::Glm)));
		assert!(
			asked.iter().skip(2).all(|(_, model)| model.is_none()),
			"the leaves that name no model: {asked:?}"
		);
	}

	// The rows keep the resolved ids, and the game the model its own leaves ran on.
	let row = store
		.latest_game_by_slug(&slug)
		.await
		.expect("read")
		.expect("there");
	assert_eq!(row.model, "moonshotai/kimi-k3.1-pro");
	let sides = store.game_sides(row.id).await.expect("read");
	assert_eq!(sides[0].model, "tencent/hy4-flash");
	assert_eq!(sides[1].model, "z-ai/glm-5.3");

	// The log names each side's model beside it, and the test leaves no file behind.
	let walked = seen_events(seen);
	let written = walked.iter().find_map(|event| match event {
		GameEvent::Finished { written_to, .. } => written_to.clone(),
		_ => None,
	});
	let path = written.expect("the log's file");
	let log = std::fs::read_to_string(&path).expect("the log is readable");
	assert!(log.contains("runs on: `tencent/hy4-flash`"), "{log}");
	assert!(log.contains("runs on: `z-ai/glm-5.3`"), "{log}");
	let _ = std::fs::remove_file(&path);
}

/// A side that names a model this game cannot reach stops it before a row is written: the game
/// is not kept as one played on another model.
#[sqlx::test(migrations = "../memory/migrations")]
async fn a_side_naming_a_model_the_game_cannot_reach_stops_it_before_a_row_is_written(
	pool: SqlitePool,
) {
	let store = store_on(pool);
	let (events, _seen) = mpsc::unbounded_channel::<GameEvent>();
	let refused = play(
		seed(two_model_scenario("local", "glm")),
		Some(Arc::clone(&store)),
		Fake::game(BTreeMap::new()),
		rulings_all(&[]),
		events,
	)
	.await
	.expect_err("a hosted game cannot reach the model on this machine");
	assert!(refused.to_string().contains("blue"), "{refused}");
	assert!(refused.to_string().contains("local"), "{refused}");
	assert!(
		store.recent_games(10).await.expect("read").is_empty(),
		"no game was kept"
	);
}
/// A long game on a server of your own, through the whole path: a store that keeps the moves, the
/// white cell as the referee, and the after-action leaf at the end. It is the soak test, so it
/// reports every turn rather than asserting a tidy ending — what it must show is that the game
/// closes at all. It needs a server, so it is ignored by default:
///
///     REFINERY_LOCAL_SMOKE=http://127.0.0.1:8080/v1 \
///     REFINERY_LOCAL_SMOKE_MODEL=<an id /v1/models lists> \
///     REFINERY_LOCAL_SMOKE_TURNS=30 \
///       cargo test a_long_game_on_a_server_of_your_own_plays_out -- --ignored --nocapture
///
/// REFINERY_LOCAL_SMOKE_MODEL_BLUE, _RED and _GREEN put a side on a model of its own; naming a
/// green one adds a third side. REFINERY_LOCAL_SMOKE_MAX_TOKENS bounds the game and
/// REFINERY_LOCAL_SMOKE_SLUG names the log it writes.
#[tokio::test]
#[ignore = "needs a model server on this machine: set REFINERY_LOCAL_SMOKE to its /v1 address"]
async fn a_long_game_on_a_server_of_your_own_plays_out() {
	let Ok(base_url) = std::env::var("REFINERY_LOCAL_SMOKE") else {
		eprintln!(
			"skipped: set REFINERY_LOCAL_SMOKE to the server's /v1 address to play this"
		);
		return;
	};
	let model =
		std::env::var("REFINERY_LOCAL_SMOKE_MODEL").unwrap_or_else(|_| "default".into());
	let side_model = |name: &str| std::env::var(name).unwrap_or_else(|_| model.clone());
	let blue = side_model("REFINERY_LOCAL_SMOKE_MODEL_BLUE");
	let red = side_model("REFINERY_LOCAL_SMOKE_MODEL_RED");
	let green = std::env::var("REFINERY_LOCAL_SMOKE_MODEL_GREEN").ok();
	let turns: usize = std::env::var("REFINERY_LOCAL_SMOKE_TURNS")
		.ok()
		.and_then(|value| value.parse().ok())
		.unwrap_or(crate::scenario::MAX_TURNS)
		.clamp(1, crate::scenario::MAX_TURNS);
	let max_tokens: u64 = std::env::var("REFINERY_LOCAL_SMOKE_MAX_TOKENS")
		.ok()
		.and_then(|value| value.parse().ok())
		.unwrap_or(4_000_000);
	let slug = std::env::var("REFINERY_LOCAL_SMOKE_SLUG").unwrap_or_else(|_| "soak".into());

	let env = Env::from_toml_str(&format!(
		"personal = \"local\"\nprovider = \"compatible\"\nor_url = \"{base_url}\"\n\
		 route = \"chat\"\nmodel = \"{model}\"\n"
	))
	.expect("a configuration for the server");
	let runner = RealRunner { env: env.clone() };

	let side = |id: &str, name: &str, objective: &str, model: &str| {
		format!(
			"[sides.{id}]\nname = \"{name}\"\nobjective = \"{objective}\"\n\
			 can = \"Ships.\"\ncannot = \"No strikes.\"\nprivate = \"Yours alone.\"\n\
			 model = \"{model}\"\n"
		)
	};
	let mut text = format!(
		"title = \"The Soak Strait\"\nturns = {turns}\nsituation = \"A strait and a convoy.\"\n\
		 {}{}",
		side("blue", "Bluefleet", "Bring it through.", &blue),
		side("red", "Redmar", "Stop it.", &red),
	);
	if let Some(green) = &green {
		text.push_str(&side("green", "Greenmark", "Keep the peace.", green));
	}
	let scenario = crate::scenario::parse(&text).expect("a scenario");

	// The store is this game's own: a file named for the game and for this process, so two soak
	// games can run side by side without one treading on the other's database.
	let file = std::env::temp_dir().join(format!("refinery-{slug}-{}.db", std::process::id()));
	let store = Arc::new(
		Store::open(&file, "/work")
			.await
			.expect("a store of this game's own"),
	);
	let seed = GameSeed {
		scenario: scenario.clone(),
		slug: slug.clone(),
		max_cost_usd: 1.0,
		max_tokens: Some(max_tokens),
		model: env.model.clone(),
		on_this_machine: crate::game_model::is_local(&env),
		ledger: Ledger::default(),
		watch_minutes: 15,
	};
	let (handle, join) = spawn_game(seed, Some(Arc::clone(&store)), env, None);
	let mut events = handle.subscribe().expect("the events are taken once");
	let started = std::time::Instant::now();
	let mut turn_started = started;
	let mut white_cell_tried: BTreeMap<usize, bool> = BTreeMap::new();
	let mut close = None;
	let mut tables = 0usize;
	while let Some(event) = events.recv().await {
		match event {
			GameEvent::MovesTable { turn, moves, notes } => {
				tables += 1;
				eprintln!(
					"turn {turn}: {} move(s) filed, {notes:?} · {} tokens ({} cached) · {:.0}s",
					moves.len(),
					handle.tokens_used(),
					handle.cached_tokens_used(),
					turn_started.elapsed().as_secs_f64(),
				);
				turn_started = std::time::Instant::now();
			}
			GameEvent::AwaitingRuling {
				turn,
				moves,
				unruled,
			} if !unruled.is_empty() => {
				let tokens_left = max_tokens.saturating_sub(handle.tokens_used());
				if white_cell_tried.insert(turn, true).is_some() {
					// The white cell was asked once already and left this table short: the driver
					// rules what is left, so the game is not wedged at it.
					let lines = unruled
						.iter()
						.map(|id| format!("{id} ok - the soak driver rules it"))
						.collect::<Vec<_>>()
						.join("\n");
					eprintln!(
						"turn {turn}: the white cell left {} unruled; the driver rules them",
						unruled.len()
					);
					handle.submit_rulings(&lines).expect("the rulings parse");
					continue;
				}
				match rule_the_table(
					&scenario,
					&moves,
					unruled.clone(),
					&handle,
					&runner,
					Some(1.0),
					Some(tokens_left.max(MIN_RUN_TOKENS)),
				)
				.await
				{
					Ok(handed) => eprintln!(
						"turn {turn}: the white cell ruled {handed} of {}",
						unruled.len()
					),
					Err(sentence) => {
						eprintln!("turn {turn}: the white cell came up short: {sentence}");
						let lines = unruled
							.iter()
							.map(|id| format!("{id} ok - the soak driver rules it"))
							.collect::<Vec<_>>()
							.join("\n");
						handle.submit_rulings(&lines).expect("the rulings parse");
					}
				}
			}
			GameEvent::Finished {
				reason,
				note,
				turns_played,
				cost_usd,
				tokens_used,
				cached_tokens,
				written_to,
				watches,
				..
			} => {
				close = Some((
					reason,
					note,
					turns_played,
					cost_usd,
					tokens_used,
					cached_tokens,
					written_to,
					watches,
				));
			}
			_ => {}
		}
	}
	let played = join.await.expect("the game joined");
	let (
		reason,
		note,
		turns_played,
		cost_usd,
		tokens_used,
		cached_tokens,
		written_to,
		watches,
	) = close.expect("the game closed");
	eprintln!(
		"closed: {reason} · {turns_played} turn(s) of {turns} · {tables} table(s) · \
		 {tokens_used} tokens ({cached_tokens} cached) · cost {cost_usd:.4} · \
		 {watches} watch(es) · log {written_to:?} · {note} · {:.0}s",
		started.elapsed().as_secs_f64(),
	);
	assert!(
		played.is_ok(),
		"the game came back with an error: {}",
		played.unwrap_err()
	);
	// The store was this game's own, so it leaves nothing behind.
	drop(store);
	for suffix in ["", "-wal", "-shm"] {
		let _ = std::fs::remove_file(format!("{}{suffix}", file.display()));
	}
}
