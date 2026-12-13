use super::*;
use crate::http::standin;

const AWARDS: &str = r#"{"spending_level":"awards","limit":10,"results":[
{"internal_id":309494502,"Award ID":"N0001917C0001","Recipient Name":"LOCKHEED MARTIN CORPORATION","Award Amount":35135514910.2,"Description":"LRIP LOT 12 ADVANCE ACQUISITION CONTRACT","Start Date":"2017-11-17","End Date":"2031-03-31","Awarding Agency":"Department of Defense","Awarding Sub Agency":"Defense Contract Management Agency","NAICS":{"code":"336411","description":"AIRCRAFT MANUFACTURING"},"generated_internal_id":"CONT_AWD_N0001917C0001_9700_-NONE_"},
{"internal_id":368379430,"Award ID":"W912NW26PA034","Recipient Name":"SIKORSKY AIRCRAFT CORPORATION","Award Amount":1762.62,"Description":null,"Start Date":null,"End Date":null,"Awarding Agency":"Department of Defense","Awarding Sub Agency":"Department of the Army","NAICS":null,"generated_internal_id":"CONT_AWD_W912NW26PA034_9700_-NONE_"}
],"page_metadata":{"page":1,"hasNext":true,"last_record_unique_id":368379430}}"#;

#[tokio::test]
async fn an_award_search_sends_what_usaspending_takes_and_reads_what_it_gives() {
	let (base, seen) = standin::serve(vec![standin::route(
		"/awards",
		200,
		"application/json",
		AWARDS,
	)]);
	let endpoints = Endpoints {
		usaspending: format!("{base}/awards"),
		..Endpoints::live()
	};
	let args = ContractLookupArgs {
		recipient: Some("Lockheed Martin".to_string()),
		agency: None,
		naics: Some("336411".to_string()),
		year: Some(2026),
		limit: Some(10),
	};
	let found = contract_lookup_in(&args, &endpoints, "2026-12-05")
		.await
		.unwrap();
	for said in [
		"contract_lookup: recipient \"Lockheed Martin\" · NAICS \"336411\" · fiscal year 2026 · USAspending · asked ",
		"1. N0001917C0001 · LOCKHEED MARTIN CORPORATION · $35,135,514,910 · 2017-11-17 → 2031-03-31\n",
		"   Department of Defense, Defense Contract Management Agency · NAICS 336411 AIRCRAFT MANUFACTURING · LRIP LOT 12 ADVANCE ACQUISITION CONTRACT · https://www.usaspending.gov/award/CONT_AWD_N0001917C0001_9700_-NONE_\n",
		"2. W912NW26PA034 · SIKORSKY AIRCRAFT CORPORATION · $1,763\n   Department of Defense, Department of the Army · https://www.usaspending.gov/award/CONT_AWD_W912NW26PA034_9700_-NONE_\n",
		"2 award(s), largest first, and there are more · contracts and orders only",
		"the window 2025-10-01 to 2026-09-30 is by action date · a description is what the agency typed\n",
	] {
		assert!(found.contains(said), "missing {said:?} in\n{found}");
	}
	let asked = seen.lock().unwrap().clone();
	assert_eq!(asked.len(), 1);
	assert!(
		asked[0].starts_with("POST /awards HTTP/1.1 | "),
		"{asked:?}"
	);
	for sent in [
		"\"recipient_search_text\":[\"Lockheed Martin\"]",
		"\"naics_codes\":[\"336411\"]",
		"\"award_type_codes\":[\"A\",\"B\",\"C\",\"D\"]",
		"\"start_date\":\"2025-10-01\"",
		"\"sort\":\"Award Amount\"",
		"\"order\":\"desc\"",
	] {
		assert!(asked[0].contains(sent), "not sent: {sent} in {asked:?}");
	}
}

#[tokio::test]
async fn an_agency_is_asked_at_both_tiers_and_a_refusal_is_passed_on() {
	let (base, seen) = standin::serve(vec![
		standin::route("/awards", 200, "application/json", AWARDS),
		standin::route(
			"/awards-bad",
			422,
			"application/json",
			r#"{"detail":"Missing value: 'filters' is a required field"}"#,
		),
	]);
	let args = ContractLookupArgs {
		recipient: None,
		agency: Some("Department of the Navy".to_string()),
		naics: None,
		year: None,
		limit: None,
	};
	contract_lookup_in(
		&args,
		&Endpoints {
			usaspending: format!("{base}/awards"),
			..Endpoints::live()
		},
		"2026-12-05",
	)
	.await
	.unwrap();
	let asked = seen.lock().unwrap().clone();
	for sent in [
		"\"tier\":\"toptier\"",
		"\"tier\":\"subtier\"",
		"\"name\":\"Department of the Navy\"",
		"\"type\":\"awarding\"",
	] {
		assert!(asked[0].contains(sent), "not sent: {sent} in {asked:?}");
	}
	assert!(
		!asked[0].contains("recipient_search_text"),
		"no recipient was asked: {asked:?}"
	);

	let refused = contract_lookup_in(
		&args,
		&Endpoints {
			usaspending: format!("{base}/awards-bad"),
			..Endpoints::live()
		},
		"2026-12-05",
	)
	.await;
	let refused = refused.expect_err("a 422 is not an answer").to_string();
	assert!(refused.contains("answered 422"), "{refused}");
	assert!(refused.contains("Missing value"), "{refused}");
}

#[tokio::test]
async fn a_bad_ask_is_refused_before_anything_is_sent() {
	let (base, seen) = standin::serve(vec![standin::route(
		"/awards",
		200,
		"application/json",
		AWARDS,
	)]);
	let endpoints = Endpoints {
		usaspending: format!("{base}/awards"),
		..Endpoints::live()
	};
	for (naics, year, limit, wrong) in [
		(Some("X".to_string()), None, None, "two to six digits"),
		(None, Some(2000), None, "from 2008"),
		(None, None, Some(0), "limit must be 1..=50"),
		(None, Some(2030), None, "from 2008"),
	] {
		let args = ContractLookupArgs {
			recipient: None,
			agency: None,
			naics,
			year,
			limit,
		};
		let refused = contract_lookup_in(&args, &endpoints, "2026-12-05")
			.await
			.expect_err("refused");
		assert!(refused.to_string().contains(wrong), "{refused}");
	}
	assert!(seen.lock().unwrap().is_empty(), "nothing was asked");
}

#[test]
fn a_window_is_a_fiscal_year_cut_at_today_and_the_default_is_the_last_365_days() {
	assert_eq!(
		window(Some(2026), "2026-12-05").unwrap(),
		("2025-10-01".to_string(), "2026-09-30".to_string())
	);
	assert_eq!(
		window(Some(2027), "2026-12-05").unwrap(),
		("2026-10-01".to_string(), "2026-12-05".to_string())
	);
	assert_eq!(window(Some(2008), "2026-12-05").unwrap().0, "2007-10-01");
	assert!(window(Some(2007), "2026-12-05").is_err());
	let (start, end) = window(None, "2026-12-05").unwrap();
	assert_eq!(end, "2026-12-05");
	assert!(start < end && start.starts_with("20"), "{start}");
}

#[test]
fn an_amount_is_dollars_grouped_without_cents() {
	assert_eq!(money(&json!(35135514910.2)), "$35,135,514,910");
	assert_eq!(money(&json!(1762.62)), "$1,763");
	assert_eq!(money(&json!(0)), "$0");
	assert_eq!(money(&json!(-1234.5)), "-$1,235");
	assert_eq!(money(&json!(999)), "$999");
	assert_eq!(money(&Value::Null), "no amount");
	assert_eq!(money(&json!("12")), "no amount");
}
