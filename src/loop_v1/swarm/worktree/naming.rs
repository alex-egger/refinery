//! Deterministic branch, worktree directory, and slug naming.

pub(crate) const REFINERY_BRANCH: &str = "loop/refinery";

pub(super) fn launch_instance_id() -> &'static str {
	static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
	ID.get_or_init(|| {
		let nanos = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.unwrap_or_default()
			.as_nanos();
		format!("{}-{nanos}", std::process::id())
	})
}

pub(super) fn sanitize_slug(raw: &str) -> String {
	let mut out = String::with_capacity(raw.len());
	for ch in raw.chars() {
		if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
			out.push(ch);
		} else {
			out.push('-');
		}
	}
	let trimmed = out.trim_matches('-');
	if trimmed.is_empty() {
		"task".to_string()
	} else {
		trimmed.to_string()
	}
}
