use super::*;

#[test]
fn adaptive_rate_pacer_escalates_on_429_and_decays_on_success() {
	let pacer = AdaptiveRatePacer::new();
	assert!(pacer.required_pacing_delay().is_none());

	pacer.note_rate_limited();
	let d1 = pacer.required_pacing_delay().unwrap();
	assert!(d1 <= Duration::from_millis(2_050));

	pacer.note_rate_limited();
	let d2 = pacer.required_pacing_delay().unwrap();
	assert!(d2 > Duration::from_millis(2_500));

	for _ in 0..5 {
		pacer.note_success();
	}
	assert!(pacer.required_pacing_delay().is_none());
}
