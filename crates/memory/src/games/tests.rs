use sqlx::SqlitePool;

use super::*;

fn store(pool: SqlitePool) -> Store {
	Store::on(pool, "/work")
}

fn sides() -> Vec<NewSide<'static>> {
	vec![
		NewSide {
			side_id: "blue",
			name: "Bluefleet",
			objective: "Move the convoy.",
			can: "Six escorts.",
			cannot: "No strikes ashore.",
			private_brief: "Your aircraft are short on hours.",
			model: "tencent/hy4-flash",
			label: "blue",
		},
		NewSide {
			side_id: "red",
			name: "Redmar",
			objective: "Stop the convoy.",
			can: "Shore guns.",
			cannot: "No mines.",
			private_brief: "You know the convoy sails at dawn.",
			model: "z-ai/glm-5.3",
			label: "red",
		},
	]
}

#[sqlx::test]
async fn a_game_is_written_moved_ruled_and_read_back(pool: SqlitePool) {
	let store = store(pool);
	let game_id = store
		.start_game(
			&NewGame {
				slug: "strait",
				title: "The Strait of Vell",
				situation: "A strait and a convoy.",
				turns: 3,
				max_cost_usd: 1.0,
				model: "moonshotai/kimi-k3.1-pro",
			},
			&sides(),
		)
		.await
		.expect("started");
	store.start_turn(game_id, 1).await.expect("a turn");
	let blue_move = store
		.add_move(&NewMove {
			game_id,
			turn: 1,
			side_id: "blue",
			intent: "Hold the flight over the convoy.",
			argument: "The givens give four hours of station time.",
			action: "The flight launches early.",
		})
		.await
		.expect("a move");
	let red_move = store
		.add_move(&NewMove {
			game_id,
			turn: 1,
			side_id: "red",
			intent: "Find the convoy at first light.",
			argument: "The coastal sensors find within forty minutes.",
			action: "The watchers sweep the northern strait.",
		})
		.await
		.expect("a move");

	// A move takes one ruling, and a second attempt at it does not overwrite the first.
	assert!(
		store
			.rule_move(blue_move, RulingWord::Ok, "stands on the givens")
			.await
			.expect("ruled")
	);
	assert!(
		!store
			.rule_move(blue_move, RulingWord::Fail, "a late second word")
			.await
			.expect("kept")
	);
	assert!(
		store
			.rule_move(red_move, RulingWord::Part, "half the watchers")
			.await
			.expect("ruled")
	);

	let moves = store.game_moves(game_id).await.expect("read");
	assert_eq!(moves.len(), 2);
	assert_eq!(moves[0].outcome, "ok");
	assert_eq!(moves[0].ruling, "stands on the givens");
	assert_eq!(moves[1].outcome, "part");

	// The sides come back without their private briefs.
	let read_sides = store.game_sides(game_id).await.expect("read");
	assert_eq!(read_sides.len(), 2);
	assert_eq!(read_sides[0].label, "blue");
	assert_eq!(read_sides[0].name, "Bluefleet");
	// Each side keeps the model that answered it, as the provider knows it.
	assert_eq!(read_sides[0].model, "tencent/hy4-flash");
	assert_eq!(read_sides[1].model, "z-ai/glm-5.3");

	// The game closes, and is found by number and by slug.
	store
		.finish_game(game_id, "played out", 0.83)
		.await
		.expect("finished");
	let row = store
		.game_by_id(game_id)
		.await
		.expect("read")
		.expect("there");
	assert_eq!(row.stop_reason, "played out");
	assert!((row.cost_usd - 0.83).abs() < 1e-9);
	// And the game keeps the model its own leaves ran on.
	assert_eq!(row.model, "moonshotai/kimi-k3.1-pro");
	let by_slug = store
		.latest_game_by_slug("strait")
		.await
		.expect("read")
		.expect("there");
	assert_eq!(by_slug.id, game_id);
	assert!(
		store
			.latest_game_by_slug("nowhere")
			.await
			.expect("read")
			.is_none()
	);
	assert_eq!(store.recent_games(10).await.expect("read").len(), 1);
}

#[sqlx::test]
async fn the_analysis_and_the_indicators_that_can_be_queried_are_kept(pool: SqlitePool) {
	let store = store(pool);
	let game_id = store
		.start_game(
			&NewGame {
				slug: "grid",
				title: "The Northglen utility",
				situation: "A tabletop.",
				turns: 2,
				max_cost_usd: 1.0,
				model: "moonshotai/kimi-k3.1-pro",
			},
			&sides(),
		)
		.await
		.expect("started");
	let analysis = Analysis {
		decision_points: vec!["Where the flight went first.".into()],
		broken_assumptions: vec![BrokenAssumption {
			side_id: "blue".into(),
			assumption: "the flight could be two places.".into(),
		}],
		indicators: vec![
			Indicator {
				text: "the flight's hours".into(),
				side_id: "blue".into(),
				query: "patrol aircraft hours".into(),
			},
			Indicator {
				text: "an observation without a query".into(),
				side_id: "red".into(),
				query: String::new(),
			},
		],
	};
	store
		.store_analysis(game_id, &analysis)
		.await
		.expect("stored");
	let row = store
		.game_by_id(game_id)
		.await
		.expect("read")
		.expect("there");
	assert!(row.analysis.contains("Decision points"), "{}", row.analysis);
	assert!(row.analysis.contains("**blue**"), "{}", row.analysis);
	let for_watch = store.indicators_for_watch(game_id).await.expect("read");
	assert_eq!(for_watch.len(), 1, "only the indicator that can be queried");
	assert_eq!(for_watch[0].query, "patrol aircraft hours");
	assert_eq!(for_watch[0].side_id, "blue");
}
