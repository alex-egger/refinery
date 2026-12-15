use super::*;

use refinery_models::hub::Quant;

/// A hit of the search, as the Hub's answers are: one file, the quantisation the row is about.
/// The publisher is the one the repository's own name carries, as the Hub's are.
fn a_hit(
	repo: &str,
	title: &str,
	architecture: &str,
	parameters: u64,
	moe: Option<Option<u64>>,
	file: &str,
	bytes: u64,
) -> Hit {
	let (publisher, _) = repo.split_once('/').unwrap_or(("", repo));
	Hit {
		repo: repo.to_string(),
		publisher: publisher.to_string(),
		title: title.to_string(),
		revision: "e4d4bafdfb96a411a163846265362aceb0b9c63a".to_string(),
		downloads: 1_620_000,
		license: Some("apache-2.0".to_string()),
		architecture: architecture.to_string(),
		parameters,
		moe,
		context_length: 40_960,
		quants: vec![Quant {
			file: file.to_string(),
			bytes,
			sha256: "0d".repeat(32),
		}],
	}
}

/// A machine with room to judge against: the fit and the pace the notes carry are read from it.
fn a_machine() -> Machine {
	Machine {
		memory: 32_000_000_000,
		free_disk: 400_000_000_000,
	}
}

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
		"/models search <words> · /models install <id> · /models remove <id> · /models use <id>"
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
fn an_unknown_id_with_a_slash_says_install_asks_the_hub() {
	let said = no_such_model("Qwen/Qwen3-30B-A3B-GGUF");
	assert!(
		said.contains("/models install Qwen/Qwen3-30B-A3B-GGUF"),
		"{said}"
	);
	assert!(
		said.contains("Hugging Face Hub"),
		"the Hub is named: {said}"
	);
	// Whose repositories are offered is said: the publishers, as the Hub spells them.
	assert!(said.contains("Qwen"), "{said}");
	assert!(said.contains("unsloth"), "{said}");
	// A plain id keeps the sentence it had: the ids on this machine are named.
	assert_eq!(no_such_model("sd2"), unknown_model("sd2"));
}

#[test]
fn an_id_with_a_slash_names_a_repository_and_maybe_its_file() {
	assert_eq!(
		repository_of("Qwen/Qwen3-4B-GGUF"),
		Some(("Qwen/Qwen3-4B-GGUF", None))
	);
	assert_eq!(
		repository_of("Qwen/Qwen3-4B-GGUF@Qwen3-4B-Q4_K_M.gguf"),
		Some(("Qwen/Qwen3-4B-GGUF", Some("Qwen3-4B-Q4_K_M.gguf")))
	);
	// A plain id is a model here, and never a repository.
	assert_eq!(repository_of("qwen3-4b"), None);
	assert_eq!(repository_of("sd-turbo"), None);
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
fn the_search_card_marks_the_experts_and_says_what_install_takes() {
	let machine = a_machine();
	let expert = a_hit(
		"Qwen/Qwen3-30B-A3B-GGUF",
		"Qwen3-30B-A3B-GGUF",
		"qwen3moe",
		30_538_673_152,
		Some(Some(3_000_000_000)),
		"Qwen3-30B-A3B-Q4_K_M.gguf",
		18_635_539_968,
	);
	let dense = a_hit(
		"unsloth/Qwen3-1.7B-GGUF",
		"Qwen3-1.7B-GGUF",
		"qwen3",
		1_720_574_976,
		None,
		"Qwen3-1.7B-Q4_K_M.gguf",
		1_107_409_472,
	);
	let lines = search_lines(&[expert.clone(), dense.clone()], machine, "qwen3");
	assert_eq!(
		lines[0],
		"2 models from Hugging Face, mixture-of-experts first"
	);
	// The mixture-of-experts model carries the diamond, and its note is on the row beside it.
	assert!(
		lines[1].starts_with("◆ Qwen3-30B-A3B-GGUF  "),
		"{}",
		lines[1]
	);
	assert!(lines[1].contains(&expert.note(machine)), "{}", lines[1]);
	assert_eq!(lines[2], "  /models install Qwen/Qwen3-30B-A3B-GGUF");
	// A dense model lines up under it, two spaces where the diamond stands.
	assert!(lines[3].starts_with("  Qwen3-1.7B-GGUF  "), "{}", lines[3]);
	assert!(lines[3].contains(&dense.note(machine)), "{}", lines[3]);
	assert_eq!(lines[4], "  /models install unsloth/Qwen3-1.7B-GGUF");
	assert_eq!(
		lines.last().map(String::as_str),
		Some(PINNED_LINE),
		"the card closes with what installing pins"
	);
}

#[test]
fn a_search_that_found_nothing_says_who_was_asked() {
	let machine = a_machine();
	let lines = search_lines(&[], machine, "qwen3");
	assert_eq!(
		lines,
		vec![format!(
			"Nothing was offered for “qwen3” from {}.",
			hub::PUBLISHERS.join(", ")
		)]
	);
	// No words: the popular ones were asked for, and the card says so without them.
	let lines = search_lines(&[], machine, "");
	assert_eq!(
		lines,
		vec![format!(
			"Nothing was offered from {}.",
			hub::PUBLISHERS.join(", ")
		)]
	);
}

#[test]
fn an_install_of_a_picked_model_carries_the_check_beside_the_download() {
	let id = "Qwen/Qwen3-30B-A3B-GGUF@Qwen3-30B-A3B-Q4_K_M.gguf";
	let lines = picked_install_lines(
		"Qwen3-30B-A3B (Q4_K_M) is here: 18.6 GB in 1 file",
		id,
		Ok("answers: 8 tokens in 1.2 s (7 tok/s)"),
	);
	assert_eq!(
		lines,
		vec![
			"Qwen3-30B-A3B (Q4_K_M) is here: 18.6 GB in 1 file".to_string(),
			"answers: 8 tokens in 1.2 s (7 tok/s)".to_string(),
			format!("/models use {id} makes it answer from the next start"),
		]
	);
	// A check that did not pass is said with its way out, and no use is named for a model
	// that did not pass it.
	let lines = picked_install_lines(
		"Qwen3-30B-A3B (Q4_K_M) is here: 18.6 GB in 1 file",
		id,
		Err("the engine did not answer with this model"),
	);
	assert_eq!(lines.len(), 3, "the download, the check, and the way out");
	assert_eq!(
		lines[1],
		"the check did not pass: the engine did not answer with this model"
	);
	assert_eq!(lines[2], format!("/models remove {id} takes it off"));
}

#[test]
fn removing_a_picked_model_says_it_is_no_longer_picked() {
	assert_eq!(
		removed_line("Qwen3-30B-A3B (Q4_K_M)", true, true),
		"Qwen3-30B-A3B (Q4_K_M) is gone, and no longer picked"
	);
	assert_eq!(
		removed_line("Qwen3-30B-A3B (Q4_K_M)", false, true),
		"Qwen3-30B-A3B (Q4_K_M) was not on this machine, and is no longer picked"
	);
	// A model of the catalogue is never picked, and nothing is said of picking.
	assert_eq!(removed_line("SD-Turbo", true, false), "SD-Turbo is gone");
	assert_eq!(
		removed_line("SD-Turbo", false, false),
		"SD-Turbo was not on this machine, and stays unchosen"
	);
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
fn the_usage_names_all_five_shapes() {
	let said = usage();
	assert!(said.contains("/models"), "{said}");
	assert!(said.contains("/models search <words>"), "{said}");
	assert!(
		said.contains("/models install <id or org/name[@file]>"),
		"{said}"
	);
	assert!(said.contains("/models use <id>"), "{said}");
	assert!(said.contains("/models remove <id>"), "{said}");
}
