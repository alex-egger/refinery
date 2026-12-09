use super::*;

#[test]
fn a_move_files_once_and_refuses_a_second() {
	let slot = MoveSlot::new();
	let args = MakeMoveArgs {
		intent: "Take the hill".into(),
		argument: "The givens give me two companies.".into(),
		action: "The companies advance at dawn.".into(),
		private_note: Some("I assume the hill is unheld.".into()),
	};
	let answer = make_move_in(&slot, &args).expect("filed");
	assert!(answer.starts_with(FINAL_MARKER), "{answer}");
	// A second call finds the slot full, before anything reads it.
	let again = make_move_in(&slot, &args).expect_err("a second move is refused");
	assert!(again.to_string().contains("already filed"), "{again}");
	let filed = slot.take().expect("a move");
	assert_eq!(filed.intent, "Take the hill");
	assert_eq!(filed.private_note, "I assume the hill is unheld.");
	assert!(slot.take().is_none(), "the slot empties when read");
}

#[test]
fn a_move_with_an_empty_part_is_refused() {
	let slot = MoveSlot::new();
	let args = MakeMoveArgs {
		intent: "  ".into(),
		argument: "argued".into(),
		action: "shown".into(),
		private_note: None,
	};
	let error = make_move_in(&slot, &args).expect_err("refused");
	assert!(error.to_string().contains("all three"), "{error}");
}

#[test]
fn the_analysis_takes_decision_points_assumptions_and_indicators() {
	let slot = AnalysisSlot::default();
	let args = WriteAnalysisArgs {
		decision_points: vec!["Whether the aircraft covered the convoy at all.".into()],
		broken_assumptions: vec![
			"nordmark: the approval authority stays at the district.".into(),
			"  ".into(),
		],
		indicators: vec![
			"nordmark: the relay hut stands (relay hut status)".into(),
			"suthland: the flight's station time (patrol aircraft hours)".into(),
			"red: an observation without a query".into(),
		],
	};
	let answer = write_analysis_in(&slot, &args).expect("written");
	assert!(answer.starts_with(FINAL_MARKER), "{answer}");
	let written = slot.0.lock().unwrap().take().expect("an analysis");
	assert_eq!(written.decision_points.len(), 1);
	assert_eq!(written.broken_assumptions.len(), 1);
	assert_eq!(written.broken_assumptions[0].side_id, "nordmark");
	assert_eq!(written.indicators.len(), 3);
	assert_eq!(written.indicators[0].query, "relay hut status");
	assert_eq!(written.indicators[2].query, "");
	assert_eq!(written.indicators[2].side_id, "red");
}

#[test]
fn an_analysis_without_decision_points_is_refused() {
	let slot = AnalysisSlot::default();
	let args = WriteAnalysisArgs {
		decision_points: vec![],
		broken_assumptions: vec![],
		indicators: vec![],
	};
	let error = write_analysis_in(&slot, &args).expect_err("refused");
	assert!(error.to_string().contains("decision point"), "{error}");
	let args_bad = WriteAnalysisArgs {
		decision_points: vec!["a point".into()],
		broken_assumptions: vec!["no colon here".into()],
		indicators: vec![],
	};
	let error = write_analysis_in(&slot, &args_bad).expect_err("refused");
	assert!(error.to_string().contains("`side: assumption`"), "{error}");
}

#[test]
fn a_ruling_files_once_and_ends_the_run_when_the_table_is_whole() {
	let slot = RulingSlot::new(vec![3, 4]);
	let answer = rule_in(
		&slot,
		&RuleArgs {
			r#move: 3,
			outcome: "part".into(),
			reason: "the argument overreaches: the givens hold no second flight".into(),
		},
	)
	.expect("filed");
	assert!(
		answer.contains("1 of 2 still want one"),
		"one move is left: {answer}"
	);
	// A second ruling on the same move is refused, and so is one for a move the table
	// does not ask about.
	let again = rule_in(
		&slot,
		&RuleArgs {
			r#move: 3,
			outcome: "ok".into(),
			reason: "a second word".into(),
		},
	)
	.expect_err("a move takes one ruling");
	assert!(again.to_string().contains("has its ruling"), "{again}");
	let other = rule_in(
		&slot,
		&RuleArgs {
			r#move: 9,
			outcome: "ok".into(),
			reason: "not on the table".into(),
		},
	)
	.expect_err("a move off the table");
	assert!(other.to_string().contains("#3, #4"), "{other}");
	let last = rule_in(
		&slot,
		&RuleArgs {
			r#move: 4,
			outcome: "fail".into(),
			reason: "the move breaks a cannot: no strikes ashore".into(),
		},
	)
	.expect("filed");
	assert!(last.starts_with(FINAL_MARKER), "{last}");
	let rulings = slot.take();
	assert_eq!(rulings.len(), 2);
	assert_eq!(rulings[0].word, RulingWord::Part);
	assert_eq!(rulings[1].word, RulingWord::Fail);
	assert!(slot.take().is_empty(), "the slot empties when read");
}

#[test]
fn a_ruling_without_a_word_or_a_reason_is_refused() {
	let slot = RulingSlot::new(vec![1]);
	let wordless = rule_in(
		&slot,
		&RuleArgs {
			r#move: 1,
			outcome: "mostly".into(),
			reason: "a reason".into(),
		},
	)
	.expect_err("the word is one of three");
	assert!(
		wordless.to_string().contains("`ok`, `part` or `fail`"),
		"{wordless}"
	);
	let reasonless = rule_in(
		&slot,
		&RuleArgs {
			r#move: 1,
			outcome: "ok".into(),
			reason: "   ".into(),
		},
	)
	.expect_err("a ruling says why");
	assert!(
		reasonless.to_string().contains("names its reason"),
		"{reasonless}"
	);
}

#[test]
fn a_whole_move_call_written_as_text_is_read_as_the_tool_takes_it() {
	let text = "Here is my move:\n```json\n{\"name\": \"make_move\", \"arguments\": {\"intent\": \"Hold the hill\", \"argument\": \"The givens give two companies.\", \"action\": \"They advance at dawn.\", \"private_note\": \"the relief is late\"}}\n```\n";
	let arguments = move_call_in_text(text).expect("a whole call");
	let args: MakeMoveArgs = serde_json::from_str(&arguments).expect("the tool's own shape");
	assert_eq!(args.intent, "Hold the hill");
	assert_eq!(args.private_note.as_deref(), Some("the relief is late"));
}

#[test]
fn prose_a_bare_move_another_tool_and_a_call_cut_short_are_not_a_call() {
	for text in [
		"I will hold the hill, because the givens give me two companies.",
		"{\"intent\": \"Hold the hill\", \"argument\": \"a\", \"action\": \"b\"}",
		"{\"name\": \"rule\", \"arguments\": {\"move\": 1, \"outcome\": \"ok\", \"reason\": \"x\"}}",
		"{\"name\": \"make_move\", \"arguments\": \"not an object\"}",
		"{\"name\": \"make_move\", \"arguments\": {\"intent\": \"only an intent\"}}",
		"{\"name\": \"make_move\", \"arguments\": {\"intent\": \"To reinforce",
	] {
		assert!(move_call_in_text(text).is_none(), "not a call: {text}");
	}
}
