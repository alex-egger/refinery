use super::super::tests::UNAUTHORIZED;
use super::*;
use crate::http::standin;

const BILLS: &str = r#"{"bills":[
{"congress":119,"introducedDate":"2025-09-17","latestAction":{"actionDate":"2025-09-17","text":"Referred to the House Committee on Rules."},"number":"730","originChamber":"House","title":"Providing for consideration of the joint resolution (H.J.Res.4)","type":"HRES","updateDate":"2026-12-05","url":"https://api.congress.gov/v3/bill/119/hres/730?format=json"},
{"congress":119,"introducedDate":"2026-03-04","latestAction":{"actionDate":"2026-12-04","text":"Passed House without amendment."},"number":"1234","originChamber":"House","title":"Missile Defense Integration Act of 2026","type":"HR","updateDate":"2026-12-04","url":"https://api.congress.gov/v3/bill/119/hr/1234?format=json"},
{"congress":119,"introducedDate":"2026-01-06","latestAction":{"actionDate":"2026-12-03","text":"Read twice and referred to the Committee on Armed Services."},"number":"45","originChamber":"Senate","title":"A bill to establish a missile defense review, and for other purposes","type":"S","updateDate":"2026-12-03","url":"https://api.congress.gov/v3/bill/119/s/45?format=json"}
],"pagination":{"count":20377,"next":"https://api.congress.gov/v3/bill/119?offset=3"},"request":{"congress":"119","contentType":"application/json","format":"json"}}"#;

fn bills(base: &str) -> Endpoints {
	Endpoints {
		congress: format!("{base}/bill"),
		..Endpoints::live()
	}
}

fn search(query: &str, bill_type: Option<&str>) -> CongressSearchArgs {
	CongressSearchArgs {
		query: query.to_string(),
		bill_type: bill_type.map(str::to_string),
		congress: Some(119),
		limit: None,
	}
}

#[tokio::test]
async fn bills_are_matched_on_titles_here_and_the_answer_says_so() {
	let (base, seen) = standin::serve(vec![standin::route(
		"/bill/119",
		200,
		"application/json",
		BILLS,
	)]);
	let found = congress_search_in(
		&search("missile defense", None),
		&bills(&base),
		&Keys::default(),
		"2026-12-05",
	)
	.await
	.unwrap();
	for said in [
		"congress_search: \"missile defense\" · the 119 Congress · asked ",
		"with the demo key, which is slow and limited\n",
		"1. HR 1234 · introduced 2026-03-04 · updated 2026-12-04 · Missile Defense Integration Act of 2026\n   last action 2026-12-04: Passed House without amendment.\n   https://www.congress.gov/bill/119th-congress/house-bill/1234\n",
		"2. S 45 · introduced 2026-01-06 · updated 2026-12-03 · A bill to establish a missile defense review, and for other purposes\n   last action 2026-12-03: Read twice and referred to the Committee on Armed Services.\n   https://www.congress.gov/bill/119th-congress/senate-bill/45\n",
		"2 of the 3 most recently updated bills hold every word, of 20377 the API lists for this Congress · the API's own search did not narrow the list when this was built, so titles were matched here",
	] {
		assert!(found.contains(said), "missing {said:?} in\n{found}");
	}
	let asked = seen.lock().unwrap().clone();
	assert!(
		asked[0].starts_with(
			"GET /bill/119?sort=updateDate+desc&limit=250&format=json&api_key=DEMO_KEY HTTP/1.1 | "
		),
		"{asked:?}"
	);

	let found = congress_search_in(
		&search("missile defense", Some("hr")),
		&bills(&base),
		&Keys::default(),
		"2026-12-05",
	)
	.await
	.unwrap();
	assert!(
		found.contains("congress_search: \"missile defense\" · HR · the 119 Congress"),
		"{found}"
	);
	assert!(
		found.contains("1 of the 3 most recently updated bills of type HR hold every word"),
		"{found}"
	);
	assert!(!found.contains("senate-bill"), "{found}");

	let found = congress_search_in(
		&search("nothing like this", None),
		&bills(&base),
		&Keys::default(),
		"2026-12-05",
	)
	.await
	.unwrap();
	assert!(
		found.contains(
			"none of the 3 most recently updated bills holds every word in its title"
		),
		"{found}"
	);
}

#[tokio::test]
async fn a_key_is_sent_and_named_and_never_said_back_when_the_api_limits_it() {
	let (base, seen) = standin::serve(vec![
		standin::route("/bill/119", 200, "application/json", BILLS),
		standin::route(
			"/bill-limited/119",
			429,
			"application/json",
			r#"{"message":"too many requests for FAKEGOVKEY0123456789"}"#,
		),
		standin::route(
			"/bill-unauthorized/119",
			403,
			"application/json",
			UNAUTHORIZED,
		),
	]);
	let keys = Keys {
		api_data_gov: Some("FAKEGOVKEY0123456789".to_string()),
		..Keys::default()
	};
	let found =
		congress_search_in(&search("missile", None), &bills(&base), &keys, "2026-12-05")
			.await
			.unwrap();
	assert!(found.contains("with the `api_data_gov` key\n"), "{found}");
	let asked = seen.lock().unwrap().clone();
	assert!(
		asked[0].contains("api_key=FAKEGOVKEY0123456789"),
		"{asked:?}"
	);

	let limited = congress_search_in(
		&search("missile", None),
		&Endpoints {
			congress: format!("{base}/bill-limited"),
			..Endpoints::live()
		},
		&keys,
		"2026-12-05",
	)
	.await
	.expect_err("limited")
	.to_string();
	assert!(
		limited.contains("congress.gov is limiting the `api_data_gov` key"),
		"{limited}"
	);
	assert!(!limited.contains("FAKEGOVKEY"), "{limited}");

	// Past its limit, the shared key is sometimes refused as unauthorized instead.
	let refused_base = || Endpoints {
		congress: format!("{base}/bill-unauthorized"),
		..Endpoints::live()
	};
	let refused = congress_search_in(
		&search("missile", None),
		&refused_base(),
		&Keys::default(),
		"2026-12-05",
	)
	.await
	.expect_err("unauthorized")
	.to_string();
	assert!(
		refused.contains(
			"congress.gov would not take the demo key, which is slow and limited (403, the \
				 key is not authorized for this API): the shared demo key is spent or paused for \
				 now"
		),
		"{refused}"
	);
	let refused = congress_search_in(
		&search("missile", None),
		&refused_base(),
		&keys,
		"2026-12-05",
	)
	.await
	.expect_err("unauthorized")
	.to_string();
	assert!(
		refused.contains(
			"would not take the `api_data_gov` key (403, the key is not authorized for this \
				 API): check at api.data.gov"
		) && !refused.contains("FAKEGOVKEY"),
		"{refused}"
	);
}

#[tokio::test]
async fn a_bill_type_a_congress_and_a_query_are_checked_before_anything_is_asked() {
	let (base, seen) = standin::serve(vec![standin::route(
		"/bill/119",
		200,
		"application/json",
		BILLS,
	)]);
	for (query, bill_type, congress, wrong) in [
		("missile", Some("house"), Some(119), "one of HR, S, HRES"),
		(
			"missile",
			None,
			Some(1),
			"congress must be a number from 110",
		),
		(
			"missile",
			None,
			Some(220),
			"congress must be a number from 110",
		),
		("!!!", None, Some(119), "two letters or more"),
	] {
		let args = CongressSearchArgs {
			query: query.to_string(),
			bill_type: bill_type.map(str::to_string),
			congress,
			limit: None,
		};
		let refused = congress_search_in(&args, &bills(&base), &Keys::default(), "2026-12-05")
			.await
			.expect_err("refused");
		assert!(refused.to_string().contains(wrong), "{refused}");
	}
	assert!(seen.lock().unwrap().is_empty(), "nothing was asked");
}
