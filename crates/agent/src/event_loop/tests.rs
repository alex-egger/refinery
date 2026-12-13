use super::*;

fn ids(offers: &[Offer]) -> Vec<&str> {
	offers.iter().map(|offer| offer.id.as_str()).collect()
}

#[test]
fn the_first_run_offers_what_is_not_here_and_one_chat_model_answers() {
	let offers = offers_of(|_| false);
	assert_eq!(
		ids(&offers),
		[
			"lfm2.5-1.2b-instruct",
			"qwen3-1.7b",
			"llama-3.2-3b-instruct",
			"qwen3-4b",
			"lfm2.5-vl-450m",
			"sd-turbo"
		]
	);
	// The chat models are one choice: the first is ticked, and it is the one that answers.
	assert_eq!(
		offers
			.iter()
			.map(|offer| offer.exclusive)
			.collect::<Vec<_>>(),
		[true, true, true, true, false, false]
	);
	// The one that reads pictures starts ticked beside it; drawing waits to be asked for.
	assert_eq!(
		offers.iter().map(|offer| offer.ticked).collect::<Vec<_>>(),
		[true, false, false, false, true, false]
	);
	assert_eq!(offers[4].bytes, 902_225_610);
	assert_eq!(offers[5].blurb, "draws pictures");
	// What is here already is not offered again, and with a chat model here none is offered.
	assert_eq!(
		ids(&offers_of(|model| model.kind == Kind::Chat)),
		["lfm2.5-vl-450m", "sd-turbo"]
	);
	// With another chat model here, the smallest that is not here starts ticked.
	let some = offers_of(|model| model.id == "qwen3-4b");
	assert_eq!(
		ids(&some),
		[
			"lfm2.5-1.2b-instruct",
			"qwen3-1.7b",
			"llama-3.2-3b-instruct",
			"lfm2.5-vl-450m",
			"sd-turbo"
		]
	);
	assert_eq!(
		some.iter().map(|offer| offer.ticked).collect::<Vec<_>>(),
		[true, false, false, true, false]
	);
	assert!(offers_of(|_| true).is_empty());
}
