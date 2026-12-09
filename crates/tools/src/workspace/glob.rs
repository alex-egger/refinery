//! Compiled file glob matching (`*`, `**`, `?`, `{a,b}`) for workspace file filters.

use regex::{Regex, RegexBuilder};

use rig::tool::ToolExecutionError;

/// Compiled file glob filter supporting `*`, `**`, `?`, and `{a,b}` alternations.
pub struct GlobMatcher {
	regex: Regex,
	match_full_path: bool,
}

impl GlobMatcher {
	pub fn new(raw_glob: &str) -> Result<Self, ToolExecutionError> {
		let trimmed = raw_glob.trim();
		if trimmed.is_empty() {
			return Err(ToolExecutionError::other("`glob` pattern cannot be empty"));
		}

		let match_full_path = trimmed.contains('/');
		let mut pattern = String::from("^");
		let chars: Vec<char> = trimmed.chars().collect();
		let mut i = 0;
		let mut brace_depth = 0usize;

		while i < chars.len() {
			match chars[i] {
				'*' => {
					if i + 1 < chars.len() && chars[i + 1] == '*' {
						if i + 2 < chars.len() && chars[i + 2] == '/' {
							pattern.push_str("(?:.+/)?");
							i += 3;
						} else {
							pattern.push_str(".*");
							i += 2;
						}
					} else {
						pattern.push_str("[^/]*");
						i += 1;
					}
				}
				'?' => {
					pattern.push_str("[^/]");
					i += 1;
				}
				'{' => {
					brace_depth += 1;
					pattern.push_str("(?:");
					i += 1;
				}
				'}' if brace_depth > 0 => {
					brace_depth -= 1;
					pattern.push(')');
					i += 1;
				}
				',' if brace_depth > 0 => {
					pattern.push('|');
					i += 1;
				}
				'.' | '+' | '(' | ')' | '[' | ']' | '^' | '$' | '|' | '\\' => {
					pattern.push('\\');
					pattern.push(chars[i]);
					i += 1;
				}
				ch => {
					pattern.push(ch);
					i += 1;
				}
			}
		}

		if brace_depth > 0 {
			return Err(ToolExecutionError::other(format!(
				"unclosed '{{' in glob pattern '{trimmed}'"
			)));
		}

		pattern.push('$');
		let regex = RegexBuilder::new(&pattern).build().map_err(|e| {
			ToolExecutionError::other(format!("invalid glob '{trimmed}': {e}"))
		})?;

		Ok(Self {
			regex,
			match_full_path,
		})
	}

	pub fn is_match(&self, rel_path: &str, file_name: &str) -> bool {
		if self.match_full_path {
			self.regex.is_match(rel_path)
		} else {
			self.regex.is_match(file_name)
		}
	}
}

#[cfg(test)]
mod tests;
