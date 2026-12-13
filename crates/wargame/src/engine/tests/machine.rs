use super::*;

#[tokio::test]
async fn a_whole_game_walks_every_transition_in_order() {
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let seed = seed(scenario());
	play(
		seed,
		None,
		Fake::game(script_two_turns()),
		rulings_all(&[1, 2, 101, 102]),
		events,
	)
	.await
	.expect("played");
	let walked = seen_events(seen);
	assert!(
		matches!(
			&walked[..],
			[
				GameEvent::Started { .. },
				GameEvent::MovesTable { .. },
				GameEvent::AwaitingRuling { .. },
				GameEvent::RulingTaken { .. },
				GameEvent::RulingTaken { .. },
				GameEvent::Ruled { .. },
				GameEvent::MovesTable { .. },
				GameEvent::AwaitingRuling { .. },
				GameEvent::RulingTaken { .. },
				GameEvent::RulingTaken { .. },
				GameEvent::Ruled { .. },
				GameEvent::Finished { .. },
			]
		),
		"{walked:?}"
	);
	// The tables the game waited on were turn 1's and turn 2's, in that order.
	let tables: Vec<usize> = walked
		.iter()
		.filter_map(|event| match event {
			GameEvent::AwaitingRuling { turn, .. } => Some(*turn),
			_ => None,
		})
		.collect();
	assert_eq!(tables, vec![1, 2]);
	// The close says the game played out at two turns and what its runs spent.
	let GameEvent::Finished {
		reason,
		turns_played,
		cost_usd,
		..
	} = walked.last().expect("the close")
	else {
		panic!("the last event is the close: {:?}", walked.last());
	};
	assert_eq!(reason, "played out");
	assert_eq!(*turns_played, 2);
	assert!((*cost_usd - 0.4).abs() < 1e-9, "{cost_usd}");
	// Every move was ruled: the tables the Ruled events carried.
	let ruled: Vec<&StoredMove> = walked
		.iter()
		.flat_map(|event| match event {
			GameEvent::Ruled { moves, .. } => moves.iter().collect(),
			_ => Vec::new(),
		})
		.collect();
	assert_eq!(ruled.len(), 4);
	assert!(
		ruled.iter().all(|play| !play.outcome.is_empty()),
		"every move was ruled"
	);
}

#[tokio::test]
async fn a_side_that_does_not_move_is_said_so_and_the_game_goes_on() {
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let mut script = script_two_turns();
	*script.get_mut("red").unwrap().get_mut(0).unwrap() = None;
	play(
		seed(scenario()),
		None,
		Fake::game(script),
		rulings_all(&[1, 2, 101, 102]),
		events,
	)
	.await
	.expect("played");
	let walked = seen_events(seen);
	// Turn 1 has one move from blue and a stated non-move from red; turn 2 has both.
	let tables: Vec<(String, Vec<String>)> = walked
		.iter()
		.filter_map(|event| match event {
			GameEvent::MovesTable { moves, notes, .. } => Some((
				moves
					.first()
					.map(|play| play.side_id.clone())
					.unwrap_or_default(),
				notes.clone(),
			)),
			_ => None,
		})
		.collect();
	assert_eq!(tables.len(), 2, "{walked:?}");
	assert_eq!(tables[0].0, "blue");
	assert_eq!(
		tables[0].1,
		vec!["`red` did not move this turn: the run ended without a move"],
		"{walked:?}"
	);
	assert_eq!(tables[1].0, "blue");
	assert!(tables[1].1.is_empty());
	// The game went on to its close.
	let GameEvent::Finished { turns_played, .. } = walked.last().expect("the close") else {
		panic!("the last event is the close: {:?}", walked.last());
	};
	assert_eq!(*turns_played, 2);
}

#[tokio::test]
async fn the_cost_cap_stops_the_game_and_says_so() {
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let mut capped = seed(scenario());
	capped.max_cost_usd = 0.2;
	play(
		capped,
		None,
		Fake::game(script_two_turns()),
		rulings_all(&[1, 2, 101, 102]),
		events,
	)
	.await
	.expect("played");
	let walked = seen_events(seen);
	// Four runs at $0.10 each: the cap is reached inside the first turn's rulings, and no
	// second table is announced.
	assert!(
		matches!(
			&walked[..],
			[
				GameEvent::Started { .. },
				GameEvent::MovesTable { .. },
				GameEvent::AwaitingRuling { .. },
				GameEvent::RulingTaken { .. },
				GameEvent::RulingTaken { .. },
				GameEvent::Ruled { .. },
				GameEvent::Finished { .. },
			]
		),
		"{walked:?}"
	);
	let GameEvent::Finished {
		reason,
		turns_played,
		..
	} = walked.last().expect("the close")
	else {
		panic!("the last event is the close: {:?}", walked.last());
	};
	assert!(reason.starts_with("cost cap:"), "{reason}");
	assert_eq!(*turns_played, 1, "{walked:?}");
}

#[tokio::test]
async fn the_seam_plays_a_whole_game_through_the_handle() {
	let seed = seed(scenario());
	let (handle, join) = spawn_game_with(seed, None, Fake::game(script_two_turns()), None);
	let mut events = handle.subscribe().expect("the events are taken once");
	// The first table: two moves, numbered without a store as 1 and 2. Rulings may arrive
	// before the table does; the game takes them when it gets there.
	assert!(
		handle
			.submit_rulings("1 ok - stands\n2 ok - stands")
			.is_ok()
	);
	// A line that is not a ruling is refused with the line named, before it goes anywhere.
	assert!(handle.submit_rulings("3 whatever - no").is_err());
	let mut awaiting = 0;
	let mut ruled: Vec<StoredMove> = Vec::new();
	let mut finished = None;
	while let Some(event) = events.recv().await {
		match event {
			GameEvent::AwaitingRuling { turn, unruled, .. } => {
				awaiting += 1;
				let lines = unruled
					.iter()
					.map(|id| format!("{id} ok - stands"))
					.collect::<Vec<_>>()
					.join("\n");
				assert_eq!(unruled.len(), 2, "turn {turn} table");
				assert!(handle.submit_rulings(&lines).is_ok());
			}
			GameEvent::Ruled { moves, .. } => ruled.extend(moves),
			GameEvent::Finished { reason, .. } => {
				finished = Some(reason);
				break;
			}
			_ => {}
		}
	}
	join.await.expect("the game task").expect("played");
	assert!(awaiting >= 1, "the tables were announced: {awaiting}");
	assert_eq!(finished, Some("played out".to_string()));
	assert_eq!(ruled.len(), 4);
	assert!(
		ruled.iter().all(|play| !play.outcome.is_empty()),
		"every move was ruled through the handle"
	);
}

/// A two-turn game played through the handle, rendered as the user reads it: the same drawing
/// functions the loop's game arm calls, over the events the machine emits. The lines the report
/// quotes are asserted here.
#[tokio::test]
async fn a_two_turn_game_reads_as_the_lines_the_user_sees() {
	let (handle, join) =
		spawn_game_with(seed(scenario()), None, Fake::game(script_two_turns()), None);
	let mut events = handle.subscribe().expect("the events are taken once");
	let mut said: Vec<String> = Vec::new();
	let mut stopped = None;
	while let Some(event) = events.recv().await {
		match event {
			GameEvent::Started {
				title,
				sides,
				turns,
				..
			} => said.extend(
				crate::transcript::started_lines(&title, &sides, turns)
					.iter()
					.map(|line| line.to_string()),
			),
			GameEvent::MovesTable { .. } => {}
			GameEvent::AwaitingRuling {
				turn,
				moves,
				unruled,
			} => {
				let mut lines = crate::transcript::moves_lines(turn, &moves, &[]);
				lines.push(crate::transcript::ruling_ask(&unruled));
				said.extend(lines.iter().map(|line| line.to_string()));
				// The user's next line is a ruling, not a prompt: one a move, as the ask said.
				let reply = unruled
					.iter()
					.map(|id| format!("{id} ok - the argument stands on the givens"))
					.collect::<Vec<_>>()
					.join("\n");
				handle.submit_rulings(&reply).expect("the line is a ruling");
			}
			GameEvent::RulingTaken {
				move_id,
				word,
				reason,
				left,
				..
			} => said.push(
				crate::transcript::ruling_taken_line(move_id, word, &reason, left).to_string(),
			),
			GameEvent::Ruled { turn, moves } => said.extend(
				crate::transcript::moves_lines(turn, &moves, &[])
					.iter()
					.map(|line| line.to_string()),
			),
			GameEvent::Finished {
				reason,
				note,
				turns_played,
				cost_usd,
				tokens_used,
				cached_tokens,
				written_to,
				watches,
			} => {
				said.extend(
					crate::transcript::finished_lines(
						&reason,
						&note,
						turns_played,
						Spend {
							cost_usd,
							tokens: tokens_used,
							cached_tokens,
						},
						written_to.as_deref(),
						watches,
					)
					.iter()
					.map(|line| line.to_string()),
				);
				stopped = Some(reason);
				break;
			}
		}
	}
	join.await.expect("the game task").expect("played");
	assert_eq!(stopped, Some("played out".to_string()));
	let said = said.join("\n");
	for line in [
		"the game is on: \"The Test Strait\" — Bluefleet vs Redmar · 2 turns",
		"turn 1 · 2 moves · ruled by you",
		"you are the referee: rule #1 and #2 — `<n> ok|part|fail - reason`, one a line",
		"#1 ok — the argument stands on the givens · 1 move still wants a ruling",
		"turn 1 · 2 moves · ruled by you",
		"ok",
		"the game is over: played out · 2 turns played · $0.4000 spent",
		"no log was written: the memory file did not keep this game",
		"no indicator of this game became a watch",
	] {
		assert!(said.contains(line), "missing `{line}` in:\n{said}");
	}
	assert!(
		!said.contains("Yours alone") && !said.contains("Red's own"),
		"no private brief reaches the user's lines:\n{said}"
	);
}

/// What a turn hands each of its sides to spend: what the cap has left, divided between them,
/// so the turn as a whole cannot pass the cap. A four-side turn spends at most what one side
/// was given.
#[tokio::test]
async fn a_turn_shares_what_the_cap_has_left_between_its_sides() {
	struct Caps(Arc<Mutex<Vec<Option<f64>>>>);
	impl SideRunner for Caps {
		async fn run_side(&self, run: SideRun) -> SideOutcome {
			self.0
				.lock()
				.unwrap_or_else(|error| error.into_inner())
				.push(run.limits.max_cost_usd);
			// No move is filed, so no table waits and the game runs its turns out.
			SideOutcome {
				spend: Spend {
					cost_usd: 0.1,
					..Spend::default()
				},
				..SideOutcome::default()
			}
		}
	}
	let seen = Arc::new(Mutex::new(Vec::new()));
	let (events, _kept) = mpsc::unbounded_channel::<GameEvent>();
	play(
		seed(scenario()),
		None,
		Caps(Arc::clone(&seen)),
		rulings_all(&[]),
		events,
	)
	.await
	.expect("played");
	let caps = seen
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.clone();
	// Turn 1 has the whole dollar between two sides; turn 2 has what turn 1 left.
	assert_eq!(
		caps,
		vec![Some(0.5), Some(0.5), Some(0.4), Some(0.4)],
		"{caps:?}"
	);
}

/// A game played on a model that prices nothing is bounded by its tokens: the cap stops it where
/// the dollars cannot, and the close says which cap it was and what the runs read and wrote.
#[tokio::test]
async fn a_game_stops_at_its_token_cap_and_says_so() {
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let mut capped = seed(scenario());
	capped.max_tokens = Some(10_000);
	let mut fake = Fake::game(script_two_turns());
	fake.tokens_per_side = 6_000;
	fake.cached_per_side = 1_500;
	play(capped, None, fake, rulings_all(&[1, 2, 101, 102]), events)
		.await
		.expect("played");
	let walked = seen_events(seen);
	// Two sides at 6,000 tokens each pass the 10,000 the cap allows inside the first turn, so no
	// second table is announced.
	assert!(
		matches!(
			&walked[..],
			[
				GameEvent::Started { .. },
				GameEvent::MovesTable { .. },
				GameEvent::AwaitingRuling { .. },
				GameEvent::RulingTaken { .. },
				GameEvent::RulingTaken { .. },
				GameEvent::Ruled { .. },
				GameEvent::Finished { .. },
			]
		),
		"{walked:?}"
	);
	let GameEvent::Finished {
		reason,
		turns_played,
		tokens_used,
		cached_tokens,
		..
	} = walked.last().expect("the close").clone()
	else {
		panic!("the last event is the close: {:?}", walked.last());
	};
	assert!(reason.starts_with("token cap:"), "{reason}");
	assert_eq!(turns_played, 1, "{walked:?}");
	assert_eq!(tokens_used, 12_000);
	assert_eq!(cached_tokens, 3_000);
}

/// What a turn hands each of its sides to read and write: what the token cap has left, divided
/// between them, so the turn as a whole cannot pass it.
#[tokio::test]
async fn a_turn_shares_what_the_token_cap_has_left_between_its_sides() {
	struct Caps(Arc<Mutex<Vec<Option<u64>>>>);
	impl SideRunner for Caps {
		async fn run_side(&self, run: SideRun) -> SideOutcome {
			self.0
				.lock()
				.unwrap_or_else(|error| error.into_inner())
				.push(run.limits.max_tokens);
			// No move is filed, so no table waits and the game runs its turns out.
			SideOutcome {
				spend: Spend {
					tokens: 1_000,
					..Spend::default()
				},
				..SideOutcome::default()
			}
		}
	}
	let seen = Arc::new(Mutex::new(Vec::new()));
	let (events, _kept) = mpsc::unbounded_channel::<GameEvent>();
	let mut capped = seed(scenario());
	capped.max_tokens = Some(100_000);
	play(
		capped,
		None,
		Caps(Arc::clone(&seen)),
		rulings_all(&[]),
		events,
	)
	.await
	.expect("played");
	let caps = seen
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.clone();
	// Turn 1 has the whole cap between two sides; turn 2 has what turn 1 left.
	assert_eq!(
		caps,
		vec![Some(50_000), Some(50_000), Some(49_000), Some(49_000)],
		"{caps:?}"
	);
}

/// A whole game played for real against a server on this machine: the smoke test that says the
/// harness reaches one end to end. It needs a server, so it is ignored by default. Start one
/// (docs/LOCAL_SWARM.md), then run it against the address it serves:
///
///     REFINERY_LOCAL_SMOKE=http://127.0.0.1:8080/v1 \
///     REFINERY_LOCAL_SMOKE_MODEL=qwen3-4b \
///       cargo test a_game_on_a_server_of_your_own_plays_out -- --ignored --nocapture
///
/// The test plays the referee, ruling every move ok as a table arrives. It runs on no store, so
/// nothing is written to the workspace and no after-action runs: what it shows is that a side's
/// briefed run reaches the server on chat completions, files its move through the make_move tool,
/// and comes back with the tokens the server counted.
#[tokio::test]
#[ignore = "needs a model server on this machine: set REFINERY_LOCAL_SMOKE to its /v1 address"]
async fn a_game_on_a_server_of_your_own_plays_out() {
	let Ok(base_url) = std::env::var("REFINERY_LOCAL_SMOKE") else {
		eprintln!(
			"skipped: set REFINERY_LOCAL_SMOKE to the server's /v1 address to play this"
		);
		return;
	};
	let model =
		std::env::var("REFINERY_LOCAL_SMOKE_MODEL").unwrap_or_else(|_| "default".to_string());
	// The route is named outright: this test is for a chat-completions server, wherever it runs.
	let env = Env::from_toml_str(&format!(
		"personal = \"local\"\nprovider = \"compatible\"\nor_url = \"{base_url}\"\n\
		 route = \"chat\"\nmodel = \"{model}\"\n"
	))
	.expect("a configuration for the server");
	// Each side names the model, so a run never falls back to the configured lead model.
	let scenario = crate::scenario::parse(&format!(
		"title = \"The Smoke Strait\"\nturns = 1\nsituation = \"A strait and a convoy.\"\n\
		 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Bring it through.\"\n\
		 can = \"Ships.\"\ncannot = \"No strikes.\"\nprivate = \"Yours alone.\"\n\
		 model = \"{model}\"\n\
		 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\n\
		 can = \"Ships.\"\ncannot = \"No strikes.\"\nprivate = \"Yours alone.\"\n\
		 model = \"{model}\"\n"
	))
	.expect("a scenario");
	let mut seed = seed(scenario);
	seed.slug = "local-smoke".to_string();
	// A server that prices nothing is bounded by its tokens, not by dollars.
	seed.max_tokens = Some(200_000);
	let (handle, join) = spawn_game(seed, None, env, None);
	let mut events = handle.subscribe().expect("the events are taken once");
	let mut filed = 0usize;
	let mut said: Vec<String> = Vec::new();
	let mut close = None;
	while let Some(event) = events.recv().await {
		match event {
			GameEvent::MovesTable { moves, notes, .. } => {
				filed += moves.len();
				said.extend(notes);
			}
			GameEvent::AwaitingRuling { unruled, .. } if !unruled.is_empty() => {
				let lines = unruled
					.iter()
					.map(|id| format!("{id} ok - the smoke test rules it"))
					.collect::<Vec<_>>()
					.join("\n");
				handle
					.submit_rulings(&lines)
					.expect("the rulings are lines that parse");
			}
			GameEvent::Finished {
				reason,
				note,
				turns_played,
				cost_usd,
				tokens_used,
				cached_tokens,
				..
			} => {
				close = Some((
					reason,
					note,
					turns_played,
					cost_usd,
					tokens_used,
					cached_tokens,
				));
			}
			_ => {}
		}
	}
	let played = join.await.expect("the game joined");
	let (reason, note, turns_played, cost_usd, tokens_used, cached_tokens) =
		close.expect("the game closed");
	eprintln!(
		"the game closed: {reason} · {turns_played} turn(s) · {tokens_used} tokens \
		 ({cached_tokens} of them cached) · cost {cost_usd:.4} · {note}"
	);
	assert!(
		played.is_ok(),
		"the game came back with an error: {}",
		played.unwrap_err()
	);
	assert!(filed > 0, "no side filed a move: {said:?}");
	assert_eq!(reason, "played out", "{note}");
	assert!(
		tokens_used > 0,
		"the server counted no tokens, so no token cap could bound a game on it: {note}"
	);
}

/// A leaf that names no model runs on the one this environment is configured for, and never on
/// the swarm's lead model: a game on a server of your own must not reach for a hosted model no
/// leaf of it named.
#[test]
fn a_leaf_that_names_no_model_runs_on_the_model_the_environment_names() {
	let env = Env::from_toml_str(
		"personal = \"local\"\nprovider = \"compatible\"\nor_url = \"http://127.0.0.1:8080/v1\"\n\
		 model = \"qwen2.5-3b-instruct-q4_k_m\"\n",
	)
	.expect("a configuration for the server");
	assert_eq!(
		leaf_model(None, &env).expect("the game's own model"),
		Some(ModelSpec::Custom("qwen2.5-3b-instruct-q4_k_m".into()))
	);
	// A side the scenario named keeps the model it named.
	assert_eq!(
		leaf_model(Some(ModelSpec::Glm), &env).expect("a named model"),
		Some(ModelSpec::Glm)
	);
}

/// A model on a server of your own must file a move before a game plays on it. A side ends its
/// turn by calling `make_move`; a model that answers in prose instead leaves "did not move this
/// turn" on the table, and the game plays on without it. A model that writes the whole call out
/// as text has its move filed all the same, and the gate says how many came that way, so a model
/// that never calls a tool is not passed off as one that does. This is the gate every model
/// passes before a game uses it, and it runs a side's real leaf — the real tool set, the real
/// `make_move` schema — so a model that only calls a simpler tool does not pass. The turn-1
/// samples hand it a one-line brief; the long sample hands it a side's real instructions:
///
///     REFINERY_LOCAL_SMOKE=http://127.0.0.1:8080/v1 \
///     REFINERY_LOCAL_SMOKE_MODEL=<an id /v1/models lists> \
///       cargo test a_model_on_a_server_of_your_own_calls_the_move_tool -- --ignored --nocapture
///
/// Every sample must file a move: a model that calls the tool only some of the time leaves turns
/// empty. `REFINERY_LOCAL_SMOKE_SAMPLES` says how many samples to run, three by default, and
/// `REFINERY_LOCAL_SMOKE_LONG_SAMPLES` how many to run against a long table, one by default;
/// zero leaves the long table out. Misses begin once the table in front of a side is long, so a
/// model that passes on turn 1 alone has not been shown to play a long game.
#[tokio::test]
#[ignore = "needs a model server on this machine: set REFINERY_LOCAL_SMOKE to its /v1 address"]
async fn a_model_on_a_server_of_your_own_calls_the_move_tool() {
	let Ok(base_url) = std::env::var("REFINERY_LOCAL_SMOKE") else {
		eprintln!(
			"skipped: set REFINERY_LOCAL_SMOKE to the server's /v1 address to play this"
		);
		return;
	};
	let model =
		std::env::var("REFINERY_LOCAL_SMOKE_MODEL").unwrap_or_else(|_| "default".to_string());
	let samples: usize = std::env::var("REFINERY_LOCAL_SMOKE_SAMPLES")
		.ok()
		.and_then(|value| value.parse().ok())
		.unwrap_or(3)
		.clamp(1, 10);
	let env = Env::from_toml_str(&format!(
		"personal = \"local\"\nprovider = \"compatible\"\nor_url = \"{base_url}\"\n\
		 route = \"chat\"\nmodel = \"{model}\"\n"
	))
	.expect("a configuration for the server");
	let runner = RealRunner { env };
	let mut filed = 0usize;
	// How many of those moves came from a call the model wrote as text rather than from the tool.
	let mut as_text = 0usize;
	let mut notes: Vec<String> = Vec::new();
	for _ in 0..samples {
		let slot = MoveSlot::new();
		let tool = RegisteredTool::from_tool(MakeMove { slot: slot.clone() });
		let run = SideRun::leaf(
			Cow::Borrowed("probe"),
			"You are Bluefleet in a matrix game. You end your run by calling make_move."
				.to_string(),
			"The situation: a strait and a convoy. It is turn 1. File your move.".to_string(),
			EndTool::Move { tool },
		)
		.with_model(Some(ModelSpec::Custom(model.clone())));
		let outcome = runner.run_side(run).await;
		if slot.take().is_some() {
			filed += 1;
			as_text += usize::from(outcome.wrote_move_as_text);
		} else {
			notes.push(outcome.note);
		}
	}
	// The gate asks at length as well. A model that calls the tool on turn 1 can stop calling it
	// once the table in front of it is long, and a long game hands a side every earlier move and
	// ruling; so this sample is a side's real leaf, handed the prompt of turn 21 of a thirty-turn
	// game with sixty ruled moves behind it.
	let long_samples: usize = std::env::var("REFINERY_LOCAL_SMOKE_LONG_SAMPLES")
		.ok()
		.and_then(|value| value.parse().ok())
		.unwrap_or(1)
		.clamp(0, 10);
	let scenario = long_scenario();
	let side = &scenario.sides[0];
	let history = a_long_table(LONG_TABLE_TURNS);
	let prompt = side_prompt(&SidePrompt {
		scenario: &scenario,
		side,
		turn: LONG_TABLE_TURNS + 1,
		history: &history,
		own_notes: "turn 1: the relief crew is short.\nturn 2: the strait narrows at the sound.",
	});
	eprintln!(
		"the long table: {} moves, {} characters in the prompt",
		LONG_TABLE_TURNS * 3,
		prompt.chars().count()
	);
	let mut long_filed = 0usize;
	let mut long_as_text = 0usize;
	for _ in 0..long_samples {
		let slot = MoveSlot::new();
		let tool = RegisteredTool::from_tool(MakeMove { slot: slot.clone() });
		let run = SideRun::leaf(
			Cow::Borrowed("probe"),
			side_instructions(&scenario, side, None),
			prompt.clone(),
			EndTool::Move { tool },
		)
		.with_model(Some(ModelSpec::Custom(model.clone())));
		let outcome = runner.run_side(run).await;
		if slot.take().is_some() {
			long_filed += 1;
			long_as_text += usize::from(outcome.wrote_move_as_text);
		} else {
			notes.push(outcome.note);
		}
	}
	eprintln!(
		"{model}: {filed} of {samples} runs on turn 1 ({as_text} written as text), and \
		 {long_filed} of {long_samples} on a long table ({long_as_text} written as text), \
		 filed a move"
	);
	assert_eq!(
		filed, samples,
		"a model that does not file a move every time cannot play a game: {notes:?}"
	);
	assert_eq!(
		long_filed, long_samples,
		"a model that stops filing a move once the table is long cannot play a long game: \
		 {notes:?}"
	);
}

/// A side that writes its whole `make_move` call as text has filed a move: the turn is not lost
/// to a model that could not call the tool. Prose, a bare move with no tool named, a call for
/// another tool and a call cut off mid-way are not a move, and a second call is refused as it is
/// when the model calls the tool twice.
#[tokio::test]
async fn a_whole_move_call_written_as_text_files_the_move() {
	let slot = MoveSlot::new();
	let tool = RegisteredTool::from_tool(MakeMove { slot: slot.clone() });
	let call = json!({
		"name": "make_move",
		"arguments": {
			"intent": "Hold the flight over the convoy.",
			"argument": "The givens give four hours of station time.",
			"action": "The flight launches at first light.",
			"private_note": "the relief crew is short",
		}
	})
	.to_string();
	let written = format!("Here is my move for this turn:\n```json\n{call}\n```\n");
	assert!(
		file_text_move(&tool, &written).await,
		"a whole call written in prose is filed"
	);
	// One move a turn, as when the tool is called twice, and the slot still holds the first.
	assert!(
		!file_text_move(&tool, &written).await,
		"a second move is refused"
	);
	let filed = slot.take().expect("the move");
	assert_eq!(filed.intent, "Hold the flight over the convoy.");
	assert_eq!(
		filed.argument,
		"The givens give four hours of station time."
	);
	assert_eq!(filed.private_note, "the relief crew is short");

	let slot = MoveSlot::new();
	let tool = RegisteredTool::from_tool(MakeMove { slot: slot.clone() });
	let not_moves = vec![
		"I will hold the flight over the convoy, because the givens give four hours."
			.to_string(),
		json!({"intent": "a", "argument": "b", "action": "c"}).to_string(),
		json!({"name": "rule", "arguments": {"move": 1, "outcome": "ok", "reason": "x"}})
			.to_string(),
		"{\"name\": \"make_move\", \"arguments\": {\"intent\": \"To reinforce".to_string(),
	];
	for text in &not_moves {
		assert!(!file_text_move(&tool, text).await, "not a move: {text}");
	}
	assert!(slot.take().is_none(), "nothing was filed");
}

/// The check a game makes of its models before its first turn, against a server on this
/// machine: every model the game will run on must file a move. It needs a server, so it is
/// ignored by default:
///
///     REFINERY_LOCAL_SMOKE=http://127.0.0.1:8080/v1 \
///     REFINERY_LOCAL_SMOKE_MODEL=<an id /v1/models lists> \
///       cargo test a_game_on_a_server_of_your_own_probes_its_models -- --ignored --nocapture
///
/// It passes when the probe files a move on the model the environment names, and fails with the
/// sentence `/wargame` refuses a game on when it does not.
#[tokio::test]
#[ignore = "needs a model server on this machine: set REFINERY_LOCAL_SMOKE to its /v1 address"]
async fn a_game_on_a_server_of_your_own_probes_its_models() {
	let Ok(base_url) = std::env::var("REFINERY_LOCAL_SMOKE") else {
		eprintln!(
			"skipped: set REFINERY_LOCAL_SMOKE to the server's /v1 address to play this"
		);
		return;
	};
	let model =
		std::env::var("REFINERY_LOCAL_SMOKE_MODEL").unwrap_or_else(|_| "default".to_string());
	let env = Env::from_toml_str(&format!(
		"personal = \"local\"\nprovider = \"compatible\"\nor_url = \"{base_url}\"\n\
		 route = \"chat\"\nmodel = \"{model}\"\n"
	))
	.expect("a configuration for the server");
	// No side names a model, so the one the environment names is the only one the game runs on.
	let scenario = crate::scenario::parse(
		"title = \"The Probe Strait\"\nturns = 2\nsituation = \"A strait and a convoy.\"\n\
		 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Bring it through.\"\n\
		 can = \"Ships.\"\ncannot = \"No strikes.\"\nprivate = \"Yours alone.\"\n\
		 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\n\
		 can = \"Ships.\"\ncannot = \"No mines.\"\nprivate = \"Red's own.\"\n",
	)
	.expect("a scenario");
	let ledger = Ledger::default();
	let runner = RealRunner { env: env.clone() };
	let started = std::time::Instant::now();
	probe_models(&scenario, &env, &runner, &ledger)
		.await
		.unwrap_or_else(|sentence| panic!("{sentence}"));
	eprintln!(
		"{model}: the probe filed a move in {:.0}s and spent {} tokens; a game on it starts",
		started.elapsed().as_secs_f64(),
		ledger.figures().tokens
	);
}

/// A game probes every model it will run on before its first turn, and refuses to start on one
/// that files no move: a model that never calls the harness's tool would leave every table
/// empty. A model two sides share is asked once, and the environment's model is asked as well,
/// because the white cell and the after-action run on it.
#[tokio::test]
async fn a_game_probes_each_model_once_and_refuses_one_that_files_no_move() {
	/// A runner that files a move for the models it knows and answers in prose for the rest,
	/// remembering which model each run was on and what it was handed.
	struct FilesFor {
		known: Vec<String>,
		asked: Arc<Mutex<Vec<(String, String)>>>,
	}

	impl SideRunner for FilesFor {
		async fn run_side(&self, run: SideRun) -> SideOutcome {
			let model = run
				.model
				.as_ref()
				.map(ToString::to_string)
				.unwrap_or_default();
			self.asked
				.lock()
				.unwrap_or_else(|error| error.into_inner())
				.push((model.clone(), run.prompt.clone()));
			if self.known.contains(&model)
				&& let EndTool::Move { tool } = run.end_tool
			{
				let mut ctx = ToolContext::default();
				let _ = tool
					.execute(
						json!({"intent": "a", "argument": "b", "action": "c"}).to_string(),
						&mut ctx,
					)
					.await;
			}
			SideOutcome {
				spend: Spend {
					tokens: 10,
					..Spend::default()
				},
				note: "prose".into(),
				..SideOutcome::default()
			}
		}
	}

	let env = Env::from_toml_str(
		"personal = \"local\"\nprovider = \"compatible\"\nor_url = \"http://127.0.0.1:8080/v1\"\n\
		 model = \"env-model\"\n",
	)
	.expect("a configuration for the server");
	// Both sides name the same model, and neither names the environment's.
	let scenario = crate::scenario::parse(
		"title = \"The Probe Strait\"\nturns = 2\nsituation = \"A strait and a convoy.\"\n\
		 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Move it.\"\ncan = \"Ships.\"\n\
		 cannot = \"No strikes.\"\nprivate = \"Yours alone.\"\nmodel = \"side-model\"\n\
		 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\ncan = \"Guns.\"\n\
		 cannot = \"No mines.\"\nprivate = \"Red's own.\"\nmodel = \"side-model\"\n",
	)
	.expect("a scenario");
	let asked = Arc::new(Mutex::new(Vec::new()));
	let ledger = Ledger::default();
	let runner = FilesFor {
		known: vec!["side-model".into(), "env-model".into()],
		asked: Arc::clone(&asked),
	};
	assert!(
		probe_models(&scenario, &env, &runner, &ledger)
			.await
			.is_ok(),
		"every model filed a move"
	);
	let asked = asked
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.clone();
	let mut models: Vec<String> = asked.iter().map(|(model, _)| model.clone()).collect();
	models.sort();
	assert_eq!(
		models,
		vec!["env-model".to_string(), "side-model".to_string()],
		"one probe a model: {asked:?}"
	);
	// Each probe is a side's real leaf at turn 1.
	assert!(
		asked
			.iter()
			.all(|(_, prompt)| prompt.contains("This is turn 1 of 2.")),
		"{asked:?}"
	);
	// What the probes spent is the game's own.
	assert_eq!(ledger.figures().tokens, 20);

	// A model that files nothing is named, and the game does not start.
	let refused = probe_models(
		&scenario,
		&env,
		&FilesFor {
			known: vec!["side-model".into()],
			asked: Arc::new(Mutex::new(Vec::new())),
		},
		&ledger,
	)
	.await
	.expect_err("the environment's model files nothing");
	assert!(refused.to_string().contains("`env-model`"), "{refused}");
	assert!(!refused.to_string().contains("side-model"), "{refused}");
}
