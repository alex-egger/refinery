use super::*;
use refinery_memory::Origin;

#[test]
fn a_source_is_shown_by_its_number_title_origin_date_and_units() {
	let source = Source {
		id: 12,
		url: "https://a.test/isr".to_string(),
		final_url: "https://a.test/isr".to_string(),
		origin: Origin::Web,
		fetched_at: "2026-12-05T18:03:11Z".to_string(),
		published_at: String::new(),
		path: String::new(),
		title: "Collection plans".to_string(),
		content_type: "text/html".to_string(),
		status: 200,
		bytes: 1_024,
		units: 5,
	};
	assert_eq!(
		source_line(&source).to_string(),
		"[S12] Collection plans (web · fetched 2026-12-05 · 5 units)"
	);
	let untitled = Source {
		title: String::new(),
		units: 1,
		..source
	};
	assert_eq!(
		source_line(&untitled).to_string(),
		"[S12] https://a.test/isr (web · fetched 2026-12-05 · 1 unit)"
	);
}
