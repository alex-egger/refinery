use super::*;

#[test]
fn the_list_names_every_model_and_where_it_stands() {
	let chat = models::first_chat();
	let vision = models::vision();
	let draw = models::draw();
	let rows = vec![
		(chat, true, 0),
		(vision, false, vision.bytes() - 412_000_000),
		(draw, false, draw.bytes()),
	];
	let lines = list_lines(&rows, chat);
	assert_eq!(lines.len(), 4, "a model a line, and the line of what to do");
	// The one that answers is marked; the others line up under it.
	assert_eq!(
		lines[0].to_string(),
		"▸ ● LFM2.5-1.2B-Instruct  lfm2.5-1.2b-instruct · 731 MB · 1.2B · answers with no key"
	);
	assert_eq!(
		lines[1].to_string(),
		"  ○ LFM2.5-VL-450M  lfm2.5-vl-450m · 412 MB of 902 MB came down · reads pictures"
	);
	assert_eq!(
		lines[2].to_string(),
		"  ○ SD-Turbo  sd-turbo · 2.6 GB · draws pictures"
	);
	assert_eq!(
		lines[3].to_string(),
		"/models install <id> · /models remove <id> · /models use <id>"
	);
}

#[test]
fn the_list_marks_whichever_chat_model_answers() {
	let other = models::find("qwen3-4b").expect("a chat model of the catalog");
	let rows = vec![
		(models::first_chat(), true, 0),
		(other, true, 0),
		(models::vision(), false, models::vision().bytes()),
	];
	let lines = list_lines(&rows, other);
	assert!(lines[0].to_string().starts_with("  ● LFM2.5-1.2B-Instruct"));
	assert!(lines[1].to_string().starts_with("▸ ● Qwen3-4B"));
	assert!(lines[2].to_string().starts_with("  ○ LFM2.5-VL-450M"));
}

#[test]
fn the_chat_model_the_session_runs_on_stays() {
	let chat = models::first_chat();
	let vision = models::vision();
	let refusal = removal_refusal(chat, Provider::Local, Some(chat))
		.expect("the model it runs on is kept");
	assert!(refusal.contains("with an API key"), "{refusal}");
	// Another chat model is not what this session runs on, and neither is anything else.
	let other = models::find("qwen3-4b").expect("a chat model of the catalog");
	assert!(removal_refusal(other, Provider::Local, Some(chat)).is_none());
	assert!(removal_refusal(chat, Provider::Compatible, Some(chat)).is_none());
	assert!(removal_refusal(chat, Provider::Anthropic, Some(chat)).is_none());
	assert!(removal_refusal(vision, Provider::Local, Some(chat)).is_none());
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
fn an_id_that_is_not_a_chat_model_says_which_ones_answer() {
	let said = not_a_chat_model("sd-turbo");
	assert!(said.contains("'sd-turbo' is not a chat model"), "{said}");
	assert!(said.contains("lfm2.5-1.2b-instruct"), "{said}");
	assert!(said.contains("qwen3-1.7b"), "{said}");
	assert!(said.contains("llama-3.2-3b-instruct"), "{said}");
	assert!(said.contains("qwen3-4b"), "{said}");
	// An id the catalog has not is the same error as anywhere else.
	assert_eq!(not_a_chat_model("sd2"), unknown_model("sd2"));
}

#[test]
fn the_fetch_note_says_what_it_will_bring_and_where_progress_is_read() {
	let vision = models::vision();
	let said = fetching_lines(vision)[0].to_string();
	assert!(said.contains("902 MB"), "{said}");
	assert!(said.contains("in 7 files"), "{said}");
	assert!(said.contains("the line over the input box"), "{said}");
	let chat = models::first_chat();
	assert!(
		fetching_lines(chat)[0].to_string().contains("in 1 file"),
		"{said}"
	);
}

#[test]
fn the_usage_names_all_four_shapes() {
	let said = usage();
	assert!(said.contains("/models"), "{said}");
	assert!(said.contains("/models install <id>"), "{said}");
	assert!(said.contains("/models use <id>"), "{said}");
	assert!(said.contains("/models remove <id>"), "{said}");
}
