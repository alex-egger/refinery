//! Slicing one page out of a row of items. The count of pages comes from `pages`, never from
//! arithmetic here, so the two answers cannot drift apart.

use crate::pages::page_count;

/// One posted row a page may hold.
pub struct Row {
	pub name: &'static str,
}

/// The slice of `rows` that page `index` holds at `per_page` rows a page. An index the page
/// count does not name holds nothing.
pub fn page<'a>(rows: &'a [Row], index: usize, per_page: usize) -> &'a [Row] {
	// The count answers how many pages exist; the `.max(1)` keeps a count of zero from
	// reading as "no page at all", which would strand one-page rows on no slice.
	let pages = page_count(rows.len(), per_page).max(1);
	if index >= pages {
		return &[];
	}
	let start = index * per_page;
	let end = (start + per_page).min(rows.len());
	&rows[start..end]
}
