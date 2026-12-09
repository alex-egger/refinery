//! LLM error classification (`serde`), `HTTP 429` rate-limit backoff, and adaptive pacing.
//!
//! Submodules:
//! - `pacer`: Adaptive AIMD post-`429` request pacer (`AdaptiveRatePacer`, `GLOBAL_RATE_PACER`).
//! - `classify`: LLM error classification (`serde`) and the retry hints in a payload.

mod classify;
mod pacer;

pub use classify::{ClassifiedLlmError, LlmErrorKind, classify_llm_error};
pub use pacer::GLOBAL_RATE_PACER;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MIN_RETRY_DELAY: Duration = Duration::from_millis(1_200);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(90);

/// Compute the sleep duration for `attempt` (`1..=max_retries`).
pub fn compute_backoff_delay(info: &ClassifiedLlmError, attempt: u32) -> Duration {
	if let Some(hint) = info.retry_after_hint {
		return (hint + Duration::from_millis(400)).clamp(MIN_RETRY_DELAY, MAX_RETRY_DELAY);
	}

	let base_ms: u64 = match info.kind {
		LlmErrorKind::RateLimited => match attempt {
			1 => 3_000,
			2 => 6_000,
			3 => 12_000,
			4 => 24_000,
			5 => 42_000,
			_ => 60_000,
		},
		_ => 1_500u64.saturating_mul(1u64 << attempt.saturating_sub(1).min(4)),
	};

	let nanos = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|d| u64::from(d.subsec_nanos()))
		.unwrap_or(0);
	let jitter_ms = (nanos % 150) * (base_ms / 1_000).max(1);

	Duration::from_millis(base_ms + jitter_ms).clamp(MIN_RETRY_DELAY, MAX_RETRY_DELAY)
}

#[cfg(test)]
mod tests;
