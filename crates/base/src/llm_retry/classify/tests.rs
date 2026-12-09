use super::*;
use serde_json::json;

#[test]
fn parses_compound_ratelimit_headers_and_529_overloaded() {
	let raw_err = json!({
		"error": {
			"code": 429,
			"message": "Rate limit reached for tokens",
			"metadata": {
				"provider_name": "Groq",
				"headers": {
					"x-ratelimit-reset-tokens": "1m5.5s"
				}
			}
		}
	})
	.to_string();

	let info = classify_llm_error(&raw_err);
	assert_eq!(info.kind, LlmErrorKind::RateLimited);
	assert_eq!(info.retry_after_hint, Some(Duration::from_secs_f64(65.5)));

	let overloaded = classify_llm_error(
		r#"HTTP 529: {"error":{"type":"overloaded_error","message":"Overloaded"}}"#,
	);
	assert_eq!(overloaded.kind, LlmErrorKind::ProviderOverloaded);
	assert!(overloaded.kind.is_retryable());
}

#[test]
fn classifies_non_retryable_context_and_auth_errors_cleanly() {
	let ctx = classify_llm_error(
		r#"{"error":{"code":"context_length_exceeded","message":"This model's maximum context length is 128000 tokens."}}"#,
	);
	assert_eq!(ctx.kind, LlmErrorKind::ContextLengthExceeded);
	assert!(!ctx.kind.is_retryable());
	assert!(ctx.format_for_tui().contains("/c"));

	let auth = classify_llm_error("HTTP 401 Unauthorized: invalid_api_key");
	assert_eq!(auth.kind, LlmErrorKind::AuthInvalid);
	assert!(!auth.kind.is_retryable());
}
