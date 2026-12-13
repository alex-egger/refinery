use refinery_base::build_info::{SourceRevision, compare_revisions};

use super::*;

#[test]
fn status_render_shows_build_current_revisions_and_restart_requirement() {
	let report = compare_revisions(
		Some("build-head".to_string()),
		Some("current-head".to_string()),
		Some(SourceRevision::new("fnv1a64:old", 10)),
		Some(SourceRevision::new("fnv1a64:new", 11)),
		24,
	);
	let rendered = render_report(&report);
	assert!(rendered.contains("state: source_drift"), "{rendered}");
	assert!(rendered.contains("build HEAD: build-head"), "{rendered}");
	assert!(
		rendered.contains("current HEAD: current-head"),
		"{rendered}"
	);
	assert!(
		rendered.contains("build source: fnv1a64:old (10 inputs)"),
		"{rendered}"
	);
	assert!(
		rendered.contains("current source: fnv1a64:new (11 inputs)"),
		"{rendered}"
	);
	assert!(rendered.contains("restart required: true"), "{rendered}");
}

#[test]
fn status_render_keeps_unavailable_restart_comparison_unknown() {
	let report = compare_revisions(None, None, None, None, 24);
	let rendered = render_report(&report);
	assert!(rendered.contains("state: unverified"), "{rendered}");
	assert!(rendered.contains("build HEAD: unknown"), "{rendered}");
	assert!(rendered.contains("current HEAD: unknown"), "{rendered}");
	assert!(rendered.contains("restart required: unknown"), "{rendered}");
	assert!(!rendered.contains("restart required: false"), "{rendered}");
}
