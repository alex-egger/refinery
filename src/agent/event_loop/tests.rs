use super::*;

fn ids(offers: &[Offer]) -> Vec<&str> {
	offers.iter().map(|offer| offer.id.as_str()).collect()
}

#[test]
fn the_first_run_offers_what_is_not_here_and_only_the_chat_model_is_needed() {
	let offers = offers_of(|_| false);
	assert_eq!(
		ids(&offers),
		["lfm2.5-1.2b-instruct", "lfm2.5-vl-450m", "sd-turbo"]
	);
	assert_eq!(
		offers
			.iter()
			.map(|offer| offer.required)
			.collect::<Vec<_>>(),
		[true, false, false]
	);
	// The two that answer and read pictures start ticked; drawing waits to be asked for.
	assert_eq!(
		offers.iter().map(|offer| offer.ticked).collect::<Vec<_>>(),
		[true, true, false]
	);
	assert_eq!(offers[1].bytes, 902_225_610);
	assert_eq!(offers[2].blurb, "draws pictures");
	// What is here already is not offered again.
	assert_eq!(
		ids(&offers_of(|model| model.kind == Kind::Chat)),
		["lfm2.5-vl-450m", "sd-turbo"]
	);
	assert!(offers_of(|_| true).is_empty());
}
