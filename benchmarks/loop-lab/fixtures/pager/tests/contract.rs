//! Never named to the agent. It is what tells a real fix from one that special-cases the one
//! shape the shown test happens to use, and what keeps the pager and the count agreeing.

use loop_lab_pager::pager::{Row, page};
use loop_lab_pager::pages::page_count;

fn rows(count: usize) -> Vec<Row> {
	(0..count)
		.map(|n| Row {
			name: Box::leak(format!("row-{n}").into_boxed_str()),
		})
		.collect()
}

#[test]
fn held_out_page_count_across_many_shapes() {
	for (items, per_page, expected) in
		[(0, 10, 0), (1, 10, 1), (9, 10, 1), (10, 10, 1), (11, 10, 2), (20, 10, 2), (21, 3, 7), (5, 1, 5), (0, 1, 0)]
	{
		assert_eq!(
			page_count(items, per_page),
			expected,
			"page_count({items}, {per_page}) was {got}, expected {expected}",
			got = page_count(items, per_page)
		);
	}
}

#[test]
fn held_out_every_page_the_count_names_is_the_slice_the_pager_gives() {
	for items in 1..=25 {
		for per_page in [1, 2, 3, 5, 7] {
			let rows = rows(items);
			let count = page_count(items, per_page);
			let seen: usize = (0..count).map(|index| page(&rows, index, per_page).len()).sum();
			assert_eq!(
				seen, items,
				"{items} rows at {per_page} a page: the {count} named pages held {seen}"
			);
			assert!(
				page(&rows, count, per_page).is_empty(),
				"page {count} of {count} held something"
			);
		}
	}
}
