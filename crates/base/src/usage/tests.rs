use super::*;

#[test]
fn accumulate_prefers_total_tokens_and_falls_back_to_sum() {
	let mut cost = 0.0;
	let mut tokens = 0;

	let s1 = TurnUsageSummary {
		input_tokens: Some(100),
		output_tokens: Some(50),
		reasoning_tokens: Some(25),
		total_tokens: Some(175),
		turn_cost: Some(0.0125),
		cached_tokens: None,
	};
	s1.accumulate(&mut cost, &mut tokens);
	assert_eq!(tokens, 175);
	assert!((cost - 0.0125).abs() < 1e-9);

	let s2 = TurnUsageSummary {
		input_tokens: Some(40),
		output_tokens: Some(10),
		reasoning_tokens: None,
		total_tokens: None,
		turn_cost: None,
		cached_tokens: None,
	};
	s2.accumulate(&mut cost, &mut tokens);
	assert_eq!(tokens, 225);
	assert!((cost - 0.0125).abs() < 1e-9);
}

#[test]
fn a_turns_cached_tokens_are_the_ones_rig_normalised() {
	// rig 0.47 carries the cached-prompt count on `cached_input_tokens`; a lookup for a
	// `cached_tokens` key in the serialized value finds nothing, and reports none.
	let usage = Usage::new()
		.input_tokens(1_000)
		.output_tokens(200)
		.total_tokens(1_200)
		.cached_input_tokens(900);
	let summary = TurnUsageSummary::from_usage(&usage);
	assert_eq!(summary.cached_tokens, Some(900));
	assert_eq!(summary.total_tokens, Some(1_200));
	// A turn that reported no cache read reports none, rather than a zero that reads as a miss.
	let plain = TurnUsageSummary::from_usage(&Usage::new().input_tokens(10).output_tokens(2));
	assert_eq!(plain.cached_tokens, None);
}
