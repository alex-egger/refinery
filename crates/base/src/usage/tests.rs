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
