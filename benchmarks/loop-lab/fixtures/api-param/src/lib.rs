//! Turning report titles into the slugs the filing system keys on.

/// Slugify a title: lowercase, and every run of characters a slug cannot hold becomes a dash.
/// Leading and trailing runs become a dash too; the slug is what it is, with no trimming.
pub fn slugify(title: &str) -> String {
	let mut slug = String::with_capacity(title.len());
	let mut previous_was_dash = false;
	for character in title.chars() {
		if character.is_ascii_alphanumeric() {
			slug.push(character.to_ascii_lowercase());
			previous_was_dash = false;
		} else if !previous_was_dash {
			slug.push('-');
			previous_was_dash = true;
		}
	}
	slug
}
