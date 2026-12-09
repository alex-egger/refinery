use super::*;

#[test]
fn page_selectors_are_checked() {
	assert_eq!(parse_pages(Some("1-3,5"), 5).unwrap(), vec![1, 2, 3, 5]);
	assert!(parse_pages(Some("0"), 5).is_err());
	assert!(parse_pages(Some("6"), 5).is_err());
	assert!(parse_pages(Some("3-2"), 5).is_err());
	assert!(parse_pages(Some("bad"), 5).is_err());
}

#[test]
fn generated_pdf_round_trips_text_and_pages() {
	let input = format!("Hello PDF\n{}", "line\n".repeat(55));
	let (bytes, pages, replacements) = render_text_pdf(&input, "Round trip").unwrap();
	assert!(bytes.starts_with(b"%PDF"));
	assert_eq!(pages, 2);
	assert_eq!(replacements, 0);
	let extracted = pdf_extract::extract_text_from_mem_by_pages(&bytes).unwrap();
	assert_eq!(extracted.len(), 2);
	assert!(extracted[0].contains("Hello PDF"), "{}", extracted[0]);
}

#[test]
fn unicode_fallback_is_counted_not_silently_dropped() {
	let (text, replacements) = builtin_font_text("a — b 😀");
	assert_eq!(text, "a - b ?");
	assert_eq!(replacements, 2);
}

#[test]
fn wrapping_bounds_lines() {
	let mut lines = Vec::new();
	wrap_line(&"word ".repeat(100), 20, &mut lines);
	assert!(lines.len() > 1);
	assert!(lines.iter().all(|line| line.chars().count() <= 20));
}
