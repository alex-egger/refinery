//! LLM error classification (`serde`), `HTTP 429` rate-limit backoff, and adaptive pacing.
//!
//! Submodules:
//! - [`pacer`]: Adaptive AIMD post-`429` request pacer (`AdaptiveRatePacer`, `GLOBAL_RATE_PACER`).

mod pacer;

pub(crate) use pacer::GLOBAL_RATE_PACER;

use std::{
	collections::BTreeMap,
	sync::LazyLock,
	time::{Duration, SystemTime, UNIX_EPOCH},
};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) const MAX_RATE_LIMIT_RETRIES: u32 = 6;
pub(crate) const MAX_TRANSIENT_RETRIES: u32 = 4;
const MIN_RETRY_DELAY: Duration = Duration::from_millis(1_200);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(90);

static HTTP_STATUS_RE: LazyLock<Regex> = LazyLock::new(|| {
	Regex::new(r"(?i)\b(?:http|status|code|error)[:\s]+([45]\d{2})\b")
		.expect("valid HTTP status regex")
});

static RETRY_MS_RE: LazyLock<Regex> = LazyLock::new(|| {
	Regex::new(r"(?i)(?:retry|try again)[^0-9]{0,20}(\d+(?:\.\d+)?)\s*ms\b")
		.expect("valid retry ms regex")
});

static RETRY_SEC_RE: LazyLock<Regex> = LazyLock::new(|| {
	Regex::new(
		r#"(?i)(?:"retryDelay"\s*:\s*"|retry\s+(?:in|after)\s+|try\s+again\s+in\s+)(\d+(?:\.\d+)?)\s*(?:s|sec|seconds)?\b"#,
	)
	.expect("valid retry sec regex")
});

static COMPOUND_MIN_SEC_RE: LazyLock<Regex> = LazyLock::new(|| {
	Regex::new(r"(?i)^(?:(\d+)m)?\s*(?:(\d+(?:\.\d+)?)s)?$")
		.expect("valid compound duration regex")
});

/// Categorized LLM / provider failure mode determining retry policy and user guidance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LlmErrorKind {
	RateLimited,
	ProviderOverloaded,
	NetworkTransient,
	ContextLengthExceeded,
	AuthInvalid,
	InsufficientCredits,
	InvalidRequest,
	Unknown,
}

impl LlmErrorKind {
	pub fn is_retryable(self) -> bool {
		matches!(
			self,
			Self::RateLimited | Self::ProviderOverloaded | Self::NetworkTransient
		)
	}

	pub fn max_retries(self) -> u32 {
		match self {
			Self::RateLimited => MAX_RATE_LIMIT_RETRIES,
			Self::ProviderOverloaded | Self::NetworkTransient => MAX_TRANSIENT_RETRIES,
			_ => 0,
		}
	}

	pub fn short_label(self) -> &'static str {
		match self {
			Self::RateLimited => "429 rate limited",
			Self::ProviderOverloaded => "provider overloaded",
			Self::NetworkTransient => "network transient error",
			Self::ContextLengthExceeded => "context window exceeded",
			Self::AuthInvalid => "authentication failed",
			Self::InsufficientCredits => "insufficient credits (402)",
			Self::InvalidRequest => "invalid model or request",
			Self::Unknown => "llm request error",
		}
	}

	pub fn remediation_tip(self) -> Option<&'static str> {
		match self {
			Self::RateLimited => Some(
				"tip: provider rate limit persisted across all backoff retries — wait briefly or switch models with `/model` (`:model`)",
			),
			Self::ProviderOverloaded => Some(
				"tip: upstream model host is overloaded — retry shortly or switch presets with `/model glm` / `/model cheap`",
			),
			Self::NetworkTransient => {
				Some("tip: check network connectivity or `or_url` endpoint in `.env.toml`")
			}
			Self::ContextLengthExceeded => Some(
				"tip: run `/c` (`:c`) to compact conversation history, or `/clear` to start fresh",
			),
			Self::AuthInvalid => {
				Some("tip: verify `personal` (API key) and `or_url` in `.env.toml`")
			}
			Self::InsufficientCredits => Some(
				"tip: top up provider credits or switch to a lower-cost model via `/model cheap`",
			),
			Self::InvalidRequest => {
				Some("tip: verify the active model ID via `/model` (`kimi`, `glm`, `cheap`)")
			}
			Self::Unknown => None,
		}
	}
}

/// Structured diagnostic extracted via `serde` from a `CompletionError` or SSE error payload.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ClassifiedLlmError {
	pub kind: LlmErrorKind,
	pub status_code: Option<u16>,
	pub provider: Option<String>,
	pub clean_message: String,
	pub retry_after_hint: Option<Duration>,
}

impl ClassifiedLlmError {
	/// Render a clean, multi-line user-facing error block with remediation advice.
	pub fn format_for_tui(&self) -> String {
		let code_badge = self
			.status_code
			.map(|c| format!(" [HTTP {c}]"))
			.unwrap_or_default();
		let prov_badge = self
			.provider
			.as_deref()
			.map(|p| format!(" via {p}"))
			.unwrap_or_default();

		let mut out = format!(
			"{}{code_badge}{prov_badge}: {}",
			self.kind.short_label(),
			self.clean_message
		);
		if let Some(tip) = self.kind.remediation_tip() {
			out.push('\n');
			out.push_str(tip);
		}
		out
	}
}

#[derive(Debug, Deserialize)]
struct ProviderErrorEnvelope {
	error: ProviderErrorDetail,
}

#[derive(Debug, Default, Deserialize)]
struct ProviderErrorDetail {
	#[serde(default)]
	message: Option<String>,
	#[serde(default)]
	code: Option<Value>,
	#[serde(default, rename = "type")]
	error_type: Option<String>,
	#[serde(default)]
	status: Option<Value>,
	#[serde(default)]
	metadata: Option<OpenRouterMetadata>,
}

#[derive(Debug, Default, Deserialize)]
struct OpenRouterMetadata {
	#[serde(default)]
	provider_name: Option<String>,
	#[serde(default)]
	raw: Option<String>,
	#[serde(default)]
	headers: BTreeMap<String, String>,
}

/// Classify raw LLM error text into a strongly-typed [`ClassifiedLlmError`].
pub(crate) fn classify_llm_error(raw: &str) -> ClassifiedLlmError {
	let trimmed = raw.trim();
	let mut status_code = extract_http_status_code(trimmed);
	let mut provider: Option<String> = None;
	let mut clean_message = trimmed.to_string();
	let mut retry_after_hint = extract_retry_delay_from_text(trimmed);
	let mut error_type_hint = String::new();

	if let Some(envelope) = extract_json_envelope(trimmed) {
		let detail = envelope.error;
		if let Some(code_num) =
			value_as_u16(&detail.code).or_else(|| value_as_u16(&detail.status))
		{
			status_code = status_code.or(Some(code_num));
		}
		if let Some(code_str) = detail.code.as_ref().and_then(Value::as_str) {
			error_type_hint.push_str(code_str);
			error_type_hint.push(' ');
		}
		if let Some(t) = &detail.error_type {
			error_type_hint.push_str(t);
			error_type_hint.push(' ');
		}
		if let Some(status_str) = detail.status.as_ref().and_then(Value::as_str) {
			error_type_hint.push_str(status_str);
			error_type_hint.push(' ');
		}
		if let Some(msg) = detail
			.message
			.as_deref()
			.map(str::trim)
			.filter(|s| !s.is_empty())
		{
			clean_message = msg.to_string();
		}

		if let Some(meta) = detail.metadata {
			provider = meta.provider_name.filter(|s| !s.trim().is_empty());
			if retry_after_hint.is_none() {
				retry_after_hint = extract_retry_from_headers(&meta.headers);
			}
			if let Some(raw_inner) = meta.raw.as_deref() {
				if retry_after_hint.is_none() {
					retry_after_hint = extract_retry_delay_from_text(raw_inner);
				}
				if (clean_message.eq_ignore_ascii_case("Provider returned error")
					|| clean_message.len() < 12)
					&& let Some(inner_env) = extract_json_envelope(raw_inner)
					&& let Some(inner_msg) = inner_env
						.error
						.message
						.as_deref()
						.map(str::trim)
						.filter(|s| !s.is_empty())
				{
					clean_message = inner_msg.to_string();
				}
			}
		}
	}

	let haystack = format!("{trimmed} {error_type_hint} {clean_message}").to_ascii_lowercase();

	let kind = if status_code == Some(429)
		|| haystack.contains("429")
		|| haystack.contains("too many requests")
		|| haystack.contains("rate limit")
		|| haystack.contains("rate_limit")
		|| haystack.contains("resource_exhausted")
		|| haystack.contains("quota exceeded")
	{
		status_code.get_or_insert(429);
		LlmErrorKind::RateLimited
	} else if status_code == Some(401)
		|| status_code == Some(403)
		|| haystack.contains("unauthorized")
		|| haystack.contains("invalid api key")
		|| haystack.contains("invalid_api_key")
		|| haystack.contains("authentication")
	{
		LlmErrorKind::AuthInvalid
	} else if status_code == Some(402)
		|| haystack.contains("insufficient credits")
		|| haystack.contains("payment required")
		|| haystack.contains("credit balance")
	{
		status_code.get_or_insert(402);
		LlmErrorKind::InsufficientCredits
	} else if status_code == Some(413)
		|| haystack.contains("context_length_exceeded")
		|| haystack.contains("maximum context length")
		|| haystack.contains("context window")
		|| haystack.contains("prompt is too long")
		|| haystack.contains("payload too large")
		|| haystack.contains("too many tokens")
	{
		LlmErrorKind::ContextLengthExceeded
	} else if matches!(status_code, Some(408 | 500 | 502 | 503 | 504 | 520..=529))
		|| haystack.contains("overloaded")
		|| haystack.contains("overloaded_error")
		|| haystack.contains("bad gateway")
		|| haystack.contains("service unavailable")
		|| haystack.contains("gateway timeout")
		|| haystack.contains("internal server error")
	{
		LlmErrorKind::ProviderOverloaded
	} else if haystack.contains("timed out")
		|| haystack.contains("timeout")
		|| haystack.contains("stalled")
		|| haystack.contains("connection reset")
		|| haystack.contains("connection refused")
		|| haystack.contains("broken pipe")
		|| haystack.contains("unexpected eof")
		|| haystack.contains("error sending request")
		|| haystack.contains("stream closed before")
	{
		LlmErrorKind::NetworkTransient
	} else if matches!(status_code, Some(400 | 404 | 422))
		|| haystack.contains("not a valid model")
		|| haystack.contains("model not found")
	{
		LlmErrorKind::InvalidRequest
	} else {
		LlmErrorKind::Unknown
	};

	ClassifiedLlmError {
		kind,
		status_code,
		provider,
		clean_message: compact_error_message(&clean_message),
		retry_after_hint,
	}
}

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

fn extract_json_envelope(s: &str) -> Option<ProviderErrorEnvelope> {
	let start = s.find('{')?;
	let end = s.rfind('}')?;
	if end <= start {
		return None;
	}
	serde_json::from_str::<ProviderErrorEnvelope>(&s[start..=end]).ok()
}

fn value_as_u16(val: &Option<Value>) -> Option<u16> {
	match val {
		Some(Value::Number(n)) => n.as_u64().and_then(|u| u16::try_from(u).ok()),
		Some(Value::String(s)) => s.trim().parse::<u16>().ok(),
		_ => None,
	}
}

fn extract_http_status_code(text: &str) -> Option<u16> {
	let caps = HTTP_STATUS_RE.captures(text)?;
	caps.get(1)?.as_str().parse::<u16>().ok()
}

fn extract_retry_from_headers(headers: &BTreeMap<String, String>) -> Option<Duration> {
	for (k, v) in headers {
		let key = k.trim().to_ascii_lowercase();
		let val = v.trim();
		if key == "retry-after"
			|| key == "x-ratelimit-reset-requests"
			|| key == "x-ratelimit-reset-tokens"
		{
			if let Some(d) = parse_header_duration(val) {
				return Some(d);
			}
		} else if key == "x-ratelimit-reset" {
			if let Ok(epoch_raw) = val.parse::<u64>() {
				let now_ms = SystemTime::now()
					.duration_since(UNIX_EPOCH)
					.ok()?
					.as_millis() as u64;
				if epoch_raw < 86_400 {
					return Some(Duration::from_secs(epoch_raw.min(120)));
				}
				let target_ms = if epoch_raw > 10_000_000_000 {
					epoch_raw
				} else {
					epoch_raw.saturating_mul(1_000)
				};
				if target_ms > now_ms {
					let delta_ms = (target_ms - now_ms).min(120_000);
					return Some(Duration::from_millis(delta_ms));
				}
			} else if let Some(d) = parse_header_duration(val) {
				return Some(d);
			}
		}
	}
	None
}

fn parse_header_duration(raw: &str) -> Option<Duration> {
	let trimmed = raw.trim();
	if trimmed.is_empty() {
		return None;
	}
	if let Some(ms_str) = trimmed.strip_suffix("ms")
		&& let Ok(ms) = ms_str.trim().parse::<f64>()
		&& ms > 0.0
	{
		return Some(Duration::from_secs_f64((ms / 1_000.0).min(120.0)));
	}
	if let Ok(secs) = trimmed.parse::<f64>()
		&& secs > 0.0
	{
		return Some(Duration::from_secs_f64(secs.min(120.0)));
	}
	if let Some(caps) = COMPOUND_MIN_SEC_RE.captures(trimmed) {
		let mins: f64 = caps
			.get(1)
			.and_then(|m| m.as_str().parse().ok())
			.unwrap_or(0.0);
		let secs: f64 = caps
			.get(2)
			.and_then(|m| m.as_str().parse().ok())
			.unwrap_or(0.0);
		let total = mins * 60.0 + secs;
		if total > 0.0 {
			return Some(Duration::from_secs_f64(total.min(120.0)));
		}
	}
	None
}

fn extract_retry_delay_from_text(text: &str) -> Option<Duration> {
	if let Some(caps) = RETRY_MS_RE.captures(text)
		&& let Ok(ms) = caps[1].parse::<f64>()
		&& ms > 0.0
	{
		return Some(Duration::from_secs_f64((ms / 1_000.0).min(120.0)));
	}

	if let Some(caps) = RETRY_SEC_RE.captures(text)
		&& let Ok(secs) = caps[1].parse::<f64>()
		&& secs > 0.0
	{
		return Some(Duration::from_secs_f64(secs.min(120.0)));
	}

	None
}

fn compact_error_message(msg: &str) -> String {
	let single = msg
		.lines()
		.map(str::trim)
		.filter(|l| !l.is_empty())
		.collect::<Vec<_>>()
		.join(" ");
	match single.char_indices().nth(280) {
		Some((idx, _)) => format!("{}…", &single[..idx]),
		None => single,
	}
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
}
