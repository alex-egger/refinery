use super::*;

fn scenario() -> Scenario {
	crate::wargame::scenario::parse(
		"title = \"The Test Strait\"\nturns = 2\nsituation = \"A strait and a convoy.\"\n\
			 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Move it.\"\ncan = \"Ships.\"\n\
			 cannot = \"No strikes.\"\nprivate = \"Yours alone.\"\n\
			 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\ncan = \"Guns.\"\n\
			 cannot = \"No mines.\"\nprivate = \"Red's own.\"\n",
	)
	.expect("a valid scenario")
}

/// A game that never asks for a move: the task stands waiting for a ruling that never comes,
/// harmless, until the test ends and drops it.
fn idle_game() -> TabGame {
	struct Inert;
	impl crate::wargame::engine::side::SideRunner for Inert {
		async fn run_side(
			&self,
			_run: crate::wargame::engine::side::SideRun,
		) -> crate::wargame::engine::side::SideOutcome {
			crate::wargame::engine::side::SideOutcome::default()
		}
	}
	let played_scenario = scenario();
	let (handle, join) = super::super::engine::spawn_game_with(
		super::super::engine::machine::GameSeed {
			scenario: played_scenario.clone(),
			slug: "test".into(),
			max_cost_usd: 1.0,
			max_tokens: None,
			model: crate::model::ModelSpec::Kimi,
			on_this_machine: false,
			ledger: super::super::engine::Ledger::default(),
			watch_minutes: 15,
		},
		None,
		Inert,
		None,
	);
	TabGame {
		handle,
		join,
		scenario: played_scenario,
		game_id: None,
		cap: 1.0,
		token_cap: None,
		env: Env::from_toml_str(
			"personal = \"sk-test\"\nprovider = \"compatible\"\n\
			 or_url = \"https://gateway.example/v1\"\nmodel = \"kimi\"\n",
		)
		.expect("a configuration for the game"),
		auto: false,
		awaiting: false,
		unruled: 0,
		running: true,
	}
}

#[tokio::test]
async fn a_second_game_is_refused_while_one_runs_and_taken_after_it_ends() {
	install(41, idle_game());
	assert!(running_in(41));
	with_game(41, |game| game.running = false);
	assert!(!running_in(41));
	// The finished entry is replaced by the next game the tab starts.
	install(41, idle_game());
	assert!(running_in(41));
}

#[tokio::test]
async fn the_events_move_the_tab_between_waiting_and_satisfied() {
	install(42, idle_game());
	note_event(
		42,
		&GameEvent::AwaitingRuling {
			turn: 1,
			moves: Vec::new(),
			unruled: vec![1, 2],
		},
	);
	assert!(hint_for(42).is_some(), "a waiting table shows its hint");
	note_event(
		42,
		&GameEvent::Ruled {
			turn: 1,
			moves: Vec::new(),
		},
	);
	assert!(hint_for(42).is_none(), "a ruled table stands the hint down");
	note_event(
		42,
		&GameEvent::Finished {
			reason: "played out".into(),
			note: String::new(),
			turns_played: 2,
			cost_usd: 0.4,
			tokens_used: 0,
			cached_tokens: 0,
			written_to: None,
			watches: 0,
		},
	);
	assert!(!running_in(42));
	assert!(hint_for(42).is_none());
}

#[test]
fn a_tab_without_a_game_has_no_hint_and_no_end() {
	assert!(hint_for(999).is_none());
	assert!(end(999).is_none());
	assert!(!running_in(999));
}

#[tokio::test]
async fn auto_that_has_no_table_to_take_stays_hands_off() {
	install(43, idle_game());
	// `auto` off, or a game not waiting: nothing is taken, and nothing turns itself off.
	assert!(!spawn_auto(43));
	with_game(43, |game| {
		game.auto = true;
		game.awaiting = false;
	});
	assert!(!spawn_auto(43));
	with_game(43, |game| game.awaiting = true);
	// Now it would run; without the boot configuration the white cell says so and stands down.
	assert!(spawn_auto(43));
	with_game(43, |game| assert!(!game.auto));
}

#[tokio::test]
async fn ending_a_game_stands_it_down_and_names_what_is_kept() {
	let mut game = idle_game();
	game.game_id = Some(7);
	install(44, game);
	let ended = end(44).expect("the tab's game");
	assert_eq!(ended.game_id, Some(7));
	assert!(!running_in(44));
	assert!(hint_for(44).is_none());
}
