use super::*;

fn text(lines: &[Line<'static>]) -> String {
	lines
		.iter()
		.map(Line::to_string)
		.collect::<Vec<_>>()
		.join("\n")
}

#[test]
fn the_card_says_what_the_session_answers_through_and_what_is_on_disk() {
	let card = text(&card(Provider::Local, &ModelSpec::Local));
	assert!(card.contains("this session"), "{card}");
	assert!(card.contains("on disk now"), "{card}");
	assert!(card.contains("config file"), "{card}");
	// Every model the machine can run is named, here or not.
	for model in models::MODELS {
		assert!(
			card.contains(model.title),
			"{} is missing: {card}",
			model.title
		);
	}
	assert!(card.contains("/setup key"), "{card}");
}

#[test]
fn a_session_that_differs_from_the_files_is_told_to_restart() {
	// The files on this machine are whatever they are; a session that says it answers through
	// something else is the one case the card has a sentence for.
	let on_disk = Env::new().ok().map(|env| env.provider);
	let session = match on_disk {
		Some(Provider::Local) | None => Provider::OpenAi,
		Some(_) => Provider::Local,
	};
	let card = text(&card(session, &ModelSpec::Local));
	assert!(card.contains("restart refinery"), "{card}");
}

#[test]
fn the_prompt_for_a_key_says_the_session_keeps_the_one_it_started_with() {
	let prompt = key_prompt();
	let shown = prompt
		.render_lines(100, 24)
		.iter()
		.map(Line::to_string)
		.collect::<Vec<_>>()
		.join("\n");
	assert!(shown.contains("restart refinery"), "{shown}");
	assert!(shown.contains("config.toml"), "{shown}");
}
