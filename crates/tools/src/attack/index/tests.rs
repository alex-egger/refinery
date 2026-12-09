use super::*;

#[test]
fn a_description_loses_its_links_and_citations_and_stops_at_a_sentence() {
	assert_eq!(
		plain(
			"Adversaries may abuse [command](https://x.test/T1059) interpreters.(Citation: TechNet) They   are everywhere.",
			600
		),
		"Adversaries may abuse command interpreters. They are everywhere."
	);
	assert_eq!(
		plain(
			"Adversaries may abuse command interpreters. They are everywhere. And more.",
			70
		),
		"Adversaries may abuse command interpreters. They are everywhere."
	);
	assert_eq!(
		plain("no sentence end here at all", 20),
		"no sentence end here…"
	);
	assert_eq!(plain(" short ", 600), "short");
	assert_eq!(
		plain("Run <code>Start-Process</code> and <b>read</b> now.", 600),
		"Run Start-Process and read now."
	);
}
