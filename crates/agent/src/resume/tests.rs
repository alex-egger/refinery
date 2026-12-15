use rig::message::Message;

use super::*;

#[test]
fn what_resume_was_asked_for() {
	assert_eq!(ask(""), Ask::List);
	assert_eq!(ask("   "), Ask::List);
	assert_eq!(ask(" 12 "), Ask::One("12"));
	assert_eq!(ask("latest"), Ask::One("latest"));
	assert_eq!(ask("forget 12"), Ask::Forget("12"));
	assert_eq!(ask("forget"), Ask::Forget(""));
	// A word that merely starts like the verb is a conversation's name to it.
	assert_eq!(ask("forgetting"), Ask::One("forgetting"));
}

#[test]
fn the_tail_is_the_last_exchanges_and_none_of_the_calls_or_the_hidden_notes() {
	let history = vec![
		Message::user("[build mode] This tab builds.\n\nmake it"),
		Message::user("first"),
		Message::assistant("one"),
		Message::tool_result(
			rig::message::ProviderCallId::new("c1").unwrap().into(),
			rig::message::ToolName::new("read_file").unwrap(),
			"the file",
		),
		Message::user("second"),
		Message::assistant("two"),
	];
	assert_eq!(
		tail(&history),
		vec![
			Exchange::Prompt("first"),
			Exchange::Reply("one"),
			Exchange::Prompt("second"),
			Exchange::Reply("two"),
		],
		"a prompt with the model's notes in front of it is not drawn"
	);

	let long: Vec<Message> = (0..10)
		.flat_map(|n| {
			[
				Message::user(format!("ask {n}")),
				Message::assistant(format!("say {n}")),
			]
		})
		.collect();
	let shown = tail(&long);
	assert_eq!(shown.len(), DRAWN);
	assert_eq!(shown[0], Exchange::Prompt("ask 7"));
	assert_eq!(shown[5], Exchange::Reply("say 9"));
}

#[test]
fn a_line_names_the_conversation_its_turns_and_what_it_took() {
	let saved = Listed {
		id: 12,
		title: "  why   the gate is red ".to_string(),
		mode: String::new(),
		turns: 1,
		tokens: 2_048,
		cost_usd: 0.0125,
		updated_at: "2026-12-13T18:03:11Z".to_string(),
	};
	let shown = line(&saved).to_string();
	assert!(shown.starts_with("#12 why the gate is red · "), "{shown}");
	assert!(
		shown.ends_with(" · 1 turn · chat · 2,048 tok · $0.0125 · 2026-12-13"),
		"{shown}"
	);

	let saved = Listed {
		mode: "build".to_string(),
		turns: 3,
		title: "x".repeat(100),
		..saved
	};
	let shown = line(&saved).to_string();
	assert!(shown.contains(" · 3 turns · build · "), "{shown}");
	assert!(
		shown.contains(&format!("{}…", "x".repeat(SHOWN - 1))),
		"{shown}"
	);
}
