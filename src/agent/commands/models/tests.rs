use super::*;

#[test]
fn the_list_names_every_model_and_where_it_stands() {
	let chat = models::by(models::Kind::Chat);
	let vision = models::by(models::Kind::Vision);
	let draw = models::by(models::Kind::Draw);
	let rows = vec![
		(chat, true, 0),
		(vision, false, vision.bytes() - 412_000_000),
		(draw, false, draw.bytes()),
	];
	let lines = list_lines(&rows);
	assert_eq!(lines.len(), 4, "a model a line, and the line of what to do");
	assert_eq!(
		lines[0].to_string(),
		"● LFM2.5-1.2B-Instruct  lfm2.5-1.2b-instruct · 731 MB · answers with no key"
	);
	assert_eq!(
		lines[1].to_string(),
		"○ LFM2.5-VL-450M  lfm2.5-vl-450m · 412 MB of 902 MB came down · reads pictures"
	);
	assert_eq!(
		lines[2].to_string(),
		"○ SD-Turbo  sd-turbo · 2.6 GB · draws pictures"
	);
	assert_eq!(
		lines[3].to_string(),
		"/models install <id> · /models remove <id>"
	);
}

#[test]
fn the_chat_model_stays_while_the_session_runs_on_it() {
	let chat = models::by(models::Kind::Chat);
	let vision = models::by(models::Kind::Vision);
	let refusal = removal_refusal(chat, Provider::Local).expect("the chat model is kept");
	assert!(refusal.contains("with an API key"), "{refusal}");
	assert!(removal_refusal(chat, Provider::Compatible).is_none());
	assert!(removal_refusal(chat, Provider::Anthropic).is_none());
	assert!(removal_refusal(vision, Provider::Local).is_none());
}

#[test]
fn an_unknown_id_lists_the_ids_there_are() {
	let said = unknown_model("sd2");
	assert!(said.contains("'sd2'"), "{said}");
	assert!(said.contains("lfm2.5-1.2b-instruct"), "{said}");
	assert!(said.contains("lfm2.5-vl-450m"), "{said}");
	assert!(said.contains("sd-turbo"), "{said}");
}

#[test]
fn the_fetch_note_says_what_it_will_bring_and_where_progress_is_read() {
	let vision = models::by(models::Kind::Vision);
	let said = fetching_lines(vision)[0].to_string();
	assert!(said.contains("902 MB"), "{said}");
	assert!(said.contains("in 7 files"), "{said}");
	assert!(said.contains("the line over the input box"), "{said}");
	let chat = models::by(models::Kind::Chat);
	assert!(
		fetching_lines(chat)[0].to_string().contains("in 1 file"),
		"{said}"
	);
}

#[test]
fn the_usage_names_all_three_shapes() {
	let said = usage();
	assert!(said.contains("/models"), "{said}");
	assert!(said.contains("/models install <id>"), "{said}");
	assert!(said.contains("/models remove <id>"), "{said}");
}
