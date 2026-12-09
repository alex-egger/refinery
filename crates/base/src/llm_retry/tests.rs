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
	assert!(delay >= Duration::from_millis(7_800) && delay <= Duration::from_millis(8_000));
}
