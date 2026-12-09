use super::super::tests::ask;
use super::*;
use crate::http::standin;
use crate::kept::scratch::Scratch;

const CRS_TEXT: &str = r#"number,url,sha1,latestPubDate,title,latestPDF,latestHTML
R47639,reports/R47639.json,ab,2026-12-04,"Presidential Medal of Freedom, and other things",files/a.pdf,files/a.html
R48000,reports/R48000.json,cd,2026-11-02,Missile Defense in the Indo-Pacific,files/b.pdf,files/b.html
IF13067,reports/IF13067.json,ef,2026-12-04,Defense Primer: U.S. Southern Command (SOUTHCOM),files/c.pdf,files/c.html
R47500,reports/R47500.json,gh,2025-06-01,China's Missile Defense Debate and Space,files/d.pdf,files/d.html
LSB10336,reports/LSB10336.json,ij,2026-12-03,"The Department's Authority to Expand Expedited Removal",files/e.pdf,files/e.html
"#;

#[tokio::test]
async fn crs_reports_are_found_by_title_and_by_number_and_the_index_is_kept() {
	let (base, seen) =
		standin::serve(vec![standin::route("/crs.csv", 200, "text/csv", CRS_TEXT)]);
	let dir = Scratch::new("crs");
	let endpoints = Endpoints {
		everycrs: format!("{base}/crs.csv"),
		..Endpoints::live()
	};
	let found = crs_search_in(&ask("missile defense"), &endpoints, Some(&dir.0))
		.await
		.unwrap();
	for said in [
		"crs_search: \"missile defense\" · EveryCRSReport's index of 5 reports, newest dated 2026-12-04 · asked ",
		"1. R48000 · 2026-11-02 · Missile Defense in the Indo-Pacific\n   https://www.everycrsreport.com/reports/R48000.html · pdf: https://crsreports.congress.gov/product/pdf/R/R48000\n",
		"2. R47500 · 2025-06-01 · China's Missile Defense Debate and Space\n   https://www.everycrsreport.com/reports/R47500.html · pdf: https://crsreports.congress.gov/product/pdf/R/R47500\n",
		"2 title(s) hold every word, newest first · 2 shown\n",
	] {
		assert!(found.contains(said), "missing {said:?} in\n{found}");
	}
	// The index was kept, whole, under the directory given.
	assert_eq!(
		std::fs::read_to_string(dir.0.join("crs.csv")).unwrap(),
		CRS_TEXT
	);
	assert_eq!(seen.lock().unwrap().len(), 1);

	let found = crs_search_in(&ask("if13067"), &endpoints, Some(&dir.0))
		.await
		.unwrap();
	assert!(found.contains("1. IF13067 · 2026-12-04 · Defense Primer: U.S. Southern Command (SOUTHCOM)\n   https://www.everycrsreport.com/reports/IF13067.html · pdf: https://crsreports.congress.gov/product/pdf/IF/IF13067\n"), "{found}");
	// A copy a day old at most is read again, and nothing is asked.
	assert_eq!(seen.lock().unwrap().len(), 1);

	let few = crs_search_in(
		&CrsSearchArgs {
			query: "missile defense".to_string(),
			limit: Some(1),
		},
		&endpoints,
		Some(&dir.0),
	)
	.await
	.unwrap();
	assert!(
		few.contains("2 title(s) hold every word, newest first · 1 shown"),
		"{few}"
	);
	assert!(!few.contains("R47500"), "{few}");
}

#[tokio::test]
async fn a_stale_index_still_answers_and_says_so() {
	let (base, _seen) = standin::serve(vec![standin::route(
		"/crs-down",
		503,
		"text/plain",
		"later",
	)]);
	let dir = Scratch::new("crs-stale");
	dir.kept("crs.csv", CRS_TEXT, 3);
	let found = crs_search_in(
		&ask("missile"),
		&Endpoints {
			everycrs: format!("{base}/crs-down"),
			..Endpoints::live()
		},
		Some(&dir.0),
	)
	.await
	.unwrap();
	assert!(
		found.contains(
			"newest dated 2026-12-04, a copy older than a day because today's download failed"
		),
		"{found}"
	);
	assert!(found.contains("2 title(s) hold every word"), "{found}");
}
