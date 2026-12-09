use super::*;

fn source(fingerprint: &str) -> Option<SourceRevision> {
	Some(SourceRevision::new(fingerprint, 7))
}

fn compare(
	build_head: Option<&str>,
	current_head: Option<&str>,
	build_source: Option<SourceRevision>,
	current_source: Option<SourceRevision>,
) -> BuildProvenance {
	compare_revisions(
		build_head.map(str::to_string),
		current_head.map(str::to_string),
		build_source,
		current_source,
		24,
	)
}

#[test]
fn provenance_truth_table_preserves_unknowns() {
	let matched = compare(Some("aaa"), Some("aaa"), source("one"), source("one"));
	assert_eq!(matched.state, ProvenanceState::Match);
	assert_eq!(matched.source_matches, Some(true));
	assert_eq!(matched.head_matches, Some(true));
	assert_eq!(matched.restart_required, Some(false));

	let head_drift = compare(Some("aaa"), Some("bbb"), source("one"), source("one"));
	assert_eq!(head_drift.state, ProvenanceState::HeadDrift);
	assert_eq!(head_drift.restart_required, Some(false));

	let source_drift = compare(Some("aaa"), Some("aaa"), source("one"), source("two"));
	assert_eq!(source_drift.state, ProvenanceState::SourceDrift);
	assert_eq!(source_drift.restart_required, Some(true));

	let source_drift_without_head = compare(None, None, source("one"), source("two"));
	assert_eq!(
		source_drift_without_head.state,
		ProvenanceState::SourceDrift
	);
	assert_eq!(source_drift_without_head.head_matches, None);
	assert_eq!(source_drift_without_head.restart_required, Some(true));

	let unknown_source = compare(Some("aaa"), Some("bbb"), None, source("one"));
	assert_eq!(unknown_source.state, ProvenanceState::Unverified);
	assert_eq!(unknown_source.source_matches, None);
	assert_eq!(unknown_source.head_matches, Some(false));
	assert_eq!(unknown_source.restart_required, None);

	let unknown_current_source = compare(Some("aaa"), Some("aaa"), source("one"), None);
	assert_eq!(unknown_current_source.state, ProvenanceState::Unverified);
	assert_eq!(unknown_current_source.restart_required, None);

	let unknown_head = compare(None, Some("bbb"), source("one"), source("one"));
	assert_eq!(unknown_head.state, ProvenanceState::Unverified);
	assert_eq!(unknown_head.source_matches, Some(true));
	assert_eq!(unknown_head.head_matches, None);
	assert_eq!(unknown_head.restart_required, None);

	let unknown = compare(None, None, None, None);
	assert_eq!(unknown.state, ProvenanceState::Unverified);
	assert_eq!(unknown.source_matches, None);
	assert_eq!(unknown.head_matches, None);
	assert_eq!(unknown.restart_required, None);
}

#[test]
fn input_count_is_part_of_source_identity() {
	let report = compare_revisions(
		None,
		None,
		Some(SourceRevision::new("same", 1)),
		Some(SourceRevision::new("same", 2)),
		24,
	);
	assert_eq!(report.source_matches, Some(false));
	assert_eq!(report.state, ProvenanceState::SourceDrift);
	assert_eq!(report.restart_required, Some(true));
}

#[test]
fn actual_package_fingerprint_is_available_and_recomputed() {
	let first = current(None, 24);
	let second = current(None, 24);
	assert!(first.current_source_fingerprint.is_some());
	assert_eq!(
		first.current_source_fingerprint,
		second.current_source_fingerprint
	);
	assert_eq!(first.current_input_count, second.current_input_count);
	assert!(first.current_input_count.is_some_and(|count| count > 0));
	println!(
		"fingerprint_input_count={} fingerprint={}",
		first.current_input_count.unwrap_or_default(),
		first
			.current_source_fingerprint
			.as_deref()
			.unwrap_or("unknown")
	);
}
