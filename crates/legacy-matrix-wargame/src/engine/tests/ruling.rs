use super::*;

#[test]
fn rulings_parse_and_refuse_with_the_line_named() {
	let parsed =
		parse_rulings("1 ok - stands\n #2 part -- half\n3 fail\n\n4 fail - because\n")
			.expect("parsed");
	assert_eq!(parsed.len(), 4);
	assert_eq!(parsed[0].move_id, 1);
	assert_eq!(parsed[0].word, RulingWord::Ok);
	assert_eq!(parsed[0].reason, "stands");
	assert_eq!(parsed[1].move_id, 2);
	assert_eq!(parsed[1].reason, "half");
	assert_eq!(parsed[2].reason, "");
	assert_eq!(parsed[3].word, RulingWord::Fail);
	let error = parse_rulings("1 yes - no").expect_err("refused");
	assert!(
		error.to_string().contains("`ok`, `part` or `fail`"),
		"{error}"
	);
	let error = parse_rulings("move along").expect_err("refused");
	assert!(error.to_string().contains("is not a ruling"), "{error}");
}

#[tokio::test]
async fn a_game_whose_side_names_an_unknown_method_refuses() {
	let mut seeded = scenario();
	seeded.sides[0].skill = Some("not-a-method".into());
	let (events, seen) = mpsc::unbounded_channel::<GameEvent>();
	let error = play(
		seed(seeded),
		None,
		Fake::game(BTreeMap::new()),
		rulings_all(&[1, 2, 101, 102]),
		events,
	)
	.await
	.expect_err("refused");
	assert!(error.to_string().contains("not-a-method"), "{error}");
	assert!(error.to_string().contains("blue"), "{error}");
	// A game that cannot begin still closes itself, so its tab is never left waiting at a
	// table that is not coming.
	let walked = seen_events(seen);
	let GameEvent::Finished { reason, .. } = walked.last().expect("the close").clone() else {
		panic!("the game closed itself: {:?}", walked.last());
	};
	assert!(reason.starts_with("stopped:"), "{reason}");
	assert!(reason.contains("not-a-method"), "{reason}");
}
