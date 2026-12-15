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
fn five_items_fill_one_page() {
	let rows = rows(5);
	assert_eq!(page_count(rows.len(), 10), 1);
	assert_eq!(page(&rows, 0, 10).len(), 5);
	assert_eq!(page(&rows, 1, 10).len(), 0);
}
