use super::*;

#[test]
fn the_flags_that_mean_nothing_without_a_key_are_refused() {
	assert!(beside_a_key(None, None, false).is_ok());
	assert!(beside_a_key(None, None, true).is_ok());
	assert!(beside_a_key(Some("https://x/v1"), None, true).is_ok());
	assert!(beside_a_key(None, Some("openai"), true).is_ok());

	let refused = beside_a_key(Some("https://x/v1"), None, false).unwrap_err();
	assert!(refused.to_string().contains("--key-stdin"), "{refused}");
	assert!(beside_a_key(None, Some("openai"), false).is_err());
}

#[test]
fn local_fetches_the_chat_model_that_answers_and_all_fetches_every_model() {
	let local = wanted_for(false);
	assert_eq!(local.len(), 1);
	assert_eq!(local[0].kind, models::Kind::Chat);

	let all = wanted_for(true);
	assert_eq!(all.len(), models::MODELS.len());
	assert!(all.iter().all(|model| models::MODELS.contains(model)));
}

#[test]
fn nothing_is_written_or_fetched_by_the_pure_parts() {
	// `save` and `fetch` are the two that touch this machine, and neither is called here: these
	// tests run beside a real configuration file and a real cache.
	assert!(wanted_for(false).iter().all(|model| !model.id.is_empty()));
}
