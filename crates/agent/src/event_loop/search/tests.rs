use super::*;

/// A machine with eight gigabytes of memory: the three small catalogue models sit comfortably
/// in it, the largest of the chat ones and the drawing one fit, and none is tight.
const KNOWN: Machine = Machine {
	memory: 8_000_000_000,
	free_disk: 2_000_000_000_000,
};

/// A machine whose memory could not be read: nothing is judged against it.
const UNREAD: Machine = Machine {
	memory: 0,
	free_disk: 0,
};

/// A machine with room enough for the test hit's largest file to be comfortable, so the fit
/// words on its rows are the ones a person would set out with.
const ROOMY: Machine = Machine {
	memory: 100_000_000_000,
	free_disk: 2_000_000_000_000,
};

/// A mixture-of-experts hit of the search, as the Hub's own answer would carry it in: three
/// quantisations, smallest first, the middle one the one Enter would fetch by default.
fn a_hit() -> Hit {
	Hit {
		repo: "Qwen/Qwen3-30B-A3B-GGUF".to_string(),
		publisher: "Qwen".to_string(),
		title: "Qwen3-30B-A3B-GGUF".to_string(),
		revision: "0123456789abcdef0123456789abcdef01234567".to_string(),
		downloads: 1_200_000,
		license: Some("apache-2.0".to_string()),
		architecture: "qwen3moe".to_string(),
		parameters: 30_500_000_000,
		moe: Some(Some(3_300_000_000)),
		context_length: 40_960,
		quants: vec![
			a_quant("Qwen3-30B-A3B-Q3_K_S.gguf", 12_000_000_000),
			a_quant("Qwen3-30B-A3B-Q4_K_M.gguf", 17_300_000_000),
			a_quant("Qwen3-30B-A3B-Q5_K_M.gguf", 21_000_000_000),
		],
	}
}

/// One file of [`a_hit`]: its name in the repository, how long it is, and the sum it is pinned
/// to, as the repository's storage reports it.
fn a_quant(file: &str, bytes: u64) -> Quant {
	Quant {
		file: file.to_string(),
		bytes,
		sha256: "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210".to_string(),
	}
}

#[test]
fn the_offers_end_with_the_fit_word_where_the_machine_was_read() {
	let offers = offers_of(|_| false, KNOWN);
	// What a model needs beside its weights decides the word, and it ends the line.
	assert_eq!(
		offers
			.iter()
			.map(|offer| offer.blurb.as_str())
			.collect::<Vec<_>>(),
		[
			"1.2B · answers with no key · comfortable",
			"1.7B · answers with no key · comfortable",
			"3B · answers with no key · comfortable",
			"4B · answers with no key · fits",
			"reads pictures · comfortable",
			"draws pictures · fits",
		]
	);
	// Where the memory could not be read nothing was judged, and the lines are the models' own.
	let offers = offers_of(|_| false, UNREAD);
	assert_eq!(
		offers
			.iter()
			.map(|offer| offer.blurb.as_str())
			.collect::<Vec<_>>(),
		[
			"1.2B · answers with no key",
			"1.7B · answers with no key",
			"3B · answers with no key",
			"4B · answers with no key",
			"reads pictures",
			"draws pictures",
		]
	);
}

#[test]
fn a_picked_offer_is_the_one_chat_model_that_answers() {
	let offer = record(
		&[a_hit()],
		"Qwen/Qwen3-30B-A3B-GGUF",
		"Qwen3-30B-A3B-Q4_K_M.gguf",
		ROOMY,
		|_| Ok(models::first_chat()),
	)
	.expect("the pick is recorded");
	assert!(offer.exclusive, "what answers is one of a kind");
	// It is recorded as the model the pick closure gave, said as the offers say one.
	assert_eq!(offer.id, "lfm2.5-1.2b-instruct");
	assert_eq!(offer.title, "LFM2.5-1.2B-Instruct");
	assert!(offer.blurb.ends_with("comfortable"));
}

#[test]
fn a_hit_shows_its_default_quant_first_and_the_rest_from_the_largest_down() {
	let shown = search_hit(&a_hit(), ROOMY);
	assert_eq!(shown.repo, "Qwen/Qwen3-30B-A3B-GGUF");
	assert_eq!(shown.title, "Qwen3-30B-A3B-GGUF");
	assert!(shown.moe, "the mixture-of-experts mark rides on the hit");
	// The row: the file Enter would fetch, its parameters, how it stands, who, how many.
	assert_eq!(
		shown.note,
		"17.3 GB · 30B in 3.3B active · comfortable · steady · Qwen · 1.2M downloads"
	);
	assert_eq!(
		shown
			.quants
			.iter()
			.map(|quant| quant.file.as_str())
			.collect::<Vec<_>>(),
		[
			"Qwen3-30B-A3B-Q4_K_M.gguf",
			"Qwen3-30B-A3B-Q5_K_M.gguf",
			"Qwen3-30B-A3B-Q3_K_S.gguf",
		]
	);
	// The first quantisation is the one the cursor starts on, and its confirmation asks once,
	// in three lines: who and under what licence, what it is pinned to, what it asks.
	let first = &shown.quants[0];
	assert_eq!(first.heading, "Install Qwen3-30B-A3B (Q4_K_M)?");
	assert_eq!(first.note, "Q4_K_M · 17.3 GB · comfortable · steady");
	assert_eq!(
		first.confirm,
		[
			"Qwen · apache-2.0 · 1.2M downloads",
			"pinned to commit 0123456789ab and to sha256 fedcba987654",
			"17.3 GB · about 21.6 GB of memory · comfortable",
		]
	);
}

#[test]
fn an_empty_search_says_what_was_asked_and_who_is_listed() {
	assert_eq!(
		nothing_line("tiny llama"),
		"Nothing was offered for “tiny llama” from LiquidAI, Qwen, unsloth, bartowski, \
		 ggml-org, lmstudio-community, mistralai, google."
	);
	// No words was the question of the popular ones, and is answered as such.
	assert_eq!(
		nothing_line(""),
		"Nothing was offered from LiquidAI, Qwen, unsloth, bartowski, ggml-org, \
		 lmstudio-community, mistralai, google."
	);
}

#[test]
fn a_pick_off_the_shown_results_is_refused_with_a_sentence() {
	let miss_repo = record(
		&[a_hit()],
		"Qwen/Qwen3-30B-GGUF",
		"Qwen3-30B-A3B-Q4_K_M.gguf",
		ROOMY,
		|_| Ok(models::first_chat()),
	)
	.expect_err("the repository was not among the results");
	assert!(miss_repo.contains("Qwen/Qwen3-30B-GGUF"), "{miss_repo}");
	let miss_file = record(
		&[a_hit()],
		"Qwen/Qwen3-30B-A3B-GGUF",
		"Qwen3-30B-A3B-Q2_K.gguf",
		ROOMY,
		|_| Ok(models::first_chat()),
	)
	.expect_err("the file is not one of the repository's");
	assert!(miss_file.contains("Qwen3-30B-A3B-Q2_K.gguf"), "{miss_file}");
}
