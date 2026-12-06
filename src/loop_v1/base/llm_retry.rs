//! LLM error classification (`serde`), `HTTP 429` rate-limit backoff, and adaptive pacing.
//!
//! Submodules:
//! - [`pacer`]: Adaptive AIMD post-`429` request pacer (`AdaptiveRatePacer`, `GLOBAL_RATE_PACER`).
//! - [`classify`]: LLM error classification (`serde`) and the retry hints in a payload.
//! - [`pacer`]: Adaptive AIMD post-`429` request pacer (`AdaptiveRatePacer`, `GLOBAL_RATE_PACER`).

mod classify;
mod pacer;

pub(crate) use classify::{ClassifiedLlmError, LlmErrorKind, classify_llm_error};
pub(crate) use pacer::GLOBAL_RATE_PACER;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MIN_RETRY_DELAY: Duration = Duration::from_millis(1_200);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(90);

/// Compute the sleep duration for `attempt` (`1..=max_retries`).
pub(crate) fn compute_backoff_delay(info: &ClassifiedLlmError, attempt: u32) -> Duration {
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
mod tests {
	use super::*;
	use serde_json::json;

	#[test]
	fn classifies_openrouter_429_and_extracts_gemini_retry_delay() {
		let raw_err = format!(
			"HttpError: status 429: {}",
			json!({
				"error": {
					"code": 429,
					"message": "Provider returned error",
					"metadata": {
						"provider_name": "Google AI Studio",
						"raw": "{\"error\":{\"code\":429,\"message\":\"Resource has been exhausted (e.g. check quota). Please retry in 7.5s.\",\"status\":\"RESOURCE_EXHAUSTED\"}}"
					}
				}
			})
		);

		let info = classify_llm_error(&raw_err);
		assert_eq!(info.kind, LlmErrorKind::RateLimited);
		assert_eq!(info.status_code, Some(429));
		assert_eq!(info.provider.as_deref(), Some("Google AI Studio"));
		assert!(info.clean_message.contains("Resource has been exhausted"));

		let delay = compute_backoff_delay(&info, 1);
		assert!(
			delay >= Duration::from_millis(7_800) && delay <= Duration::from_millis(8_000)
		);
	}
}
