//! Adaptive post-`HTTP 429` request pacer (`AdaptiveRatePacer`).

use std::{
	sync::{LazyLock, Mutex},
	time::{Duration, Instant},
};

/// Global adaptive pacer that smooths request bursts immediately following `HTTP 429` responses.
pub(crate) static GLOBAL_RATE_PACER: LazyLock<AdaptiveRatePacer> =
	LazyLock::new(AdaptiveRatePacer::new);

#[derive(Debug, Default)]
struct PacerInner {
	cooldown_gap: Duration,
	next_allowed_at: Option<Instant>,
}

/// Smooths back-to-back LLM turn bursts after hitting a `429` by enforcing a brief
/// decaying inter-request gap (`2s → 4s → 6s` on repeated 429s, halving on clean turns).
#[derive(Debug, Default)]
pub(crate) struct AdaptiveRatePacer {
	inner: Mutex<PacerInner>,
}

impl AdaptiveRatePacer {
	pub fn new() -> Self {
		Self::default()
	}

	/// Record a `429` rate-limit hit, escalating the post-recovery pacing gap.
	pub fn note_rate_limited(&self) {
		let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		let next_gap = if guard.cooldown_gap.is_zero() {
			Duration::from_millis(2_000)
		} else {
			(guard.cooldown_gap * 2).min(Duration::from_secs(6))
		};
		guard.cooldown_gap = next_gap;
		guard.next_allowed_at = Some(Instant::now() + next_gap);
	}

	/// Record a clean turn/step completion, decaying any post-429 pacing gap toward zero.
	pub fn note_success(&self) {
		let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		if guard.cooldown_gap.is_zero() {
			return;
		}
		let decayed = guard.cooldown_gap / 2;
		if decayed < Duration::from_millis(400) {
			guard.cooldown_gap = Duration::ZERO;
			guard.next_allowed_at = None;
		} else {
			guard.cooldown_gap = decayed;
			guard.next_allowed_at = Some(Instant::now() + decayed);
		}
	}

	/// Remaining pacing delay (if any) that should elapse before firing the next request.
	pub fn required_pacing_delay(&self) -> Option<Duration> {
		let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
		let target = guard.next_allowed_at?;
		let now = Instant::now();
		(target > now).then(|| target - now)
	}
}

#[cfg(test)]
mod tests {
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
}
