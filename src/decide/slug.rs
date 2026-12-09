//! The name a question becomes: the slug under which `decisions/<slug>.md` is written. It is
//! made only of the letters the question leaves, so it can never name a path outside the
//! workspace, and it is made unique against the decisions already kept.

use crate::memory::Store;

/// The most characters a slug holds, so the file's name stays on one line.
const MOST_CHARS: usize = 48;

/// The word a question that leaves nothing readable becomes, so a report always has a name.
const FALLBACK: &str = "decision";

/// The slug the question folds to, before it is made unique: lowercase letters, digits and
/// the hyphens between them. No dot, no separator, no parent directory: it is a file name
/// inside `decisions/` or it is nothing.
pub(crate) fn draft(question: &str) -> String {
	let mut slug = String::new();
	let mut hyphen = true;
	for character in question.chars() {
		if character.is_ascii_alphanumeric() {
			slug.push(character.to_ascii_lowercase());
			hyphen = false;
		} else if !hyphen {
			slug.push('-');
			hyphen = true;
		}
	}
	while slug.ends_with('-') {
		slug.pop();
	}
	if slug.is_empty() {
		return FALLBACK.to_string();
	}
	if slug.chars().count() > MOST_CHARS {
		let cut: String = slug.chars().take(MOST_CHARS).collect();
		return cut.trim_end_matches('-').to_string();
	}
	slug
}

/// The slug made unique against the decisions already kept: the question's own, then `-2`,
/// `-3`, and past those the day. A question already kept is never opened twice, so a suffix
/// means a different question that folds to the same words.
pub(crate) async fn unique(store: &Store, question: &str) -> sqlx::Result<String> {
	let first = draft(question);
	let mut candidate = first.clone();
	let mut suffix = 2;
	while store.decision_slug_taken(&candidate).await? {
		if suffix > 50 {
			candidate = format!(
				"{}-{}",
				first,
				crate::memory::now().get(..10).unwrap_or("day")
			);
			break;
		}
		candidate = format!("{first}-{suffix}");
		suffix += 1;
	}
	Ok(candidate)
}

#[cfg(test)]
mod tests;
