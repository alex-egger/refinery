//! How many pages a row of items fills. Every paging surface answers with this count, so the
//! arithmetic lives here once and the rest of the crate reads it.

/// How many whole or partial pages `items` rows fill at `per_page` rows a page. A page that
/// holds fewer rows than `per_page` is still a page, and an empty row fills no pages.
pub fn page_count(items: usize, per_page: usize) -> usize {
	if per_page == 0 {
		return 0;
	}
	items / per_page
}
