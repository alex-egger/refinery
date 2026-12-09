use super::super::tests::UNAUTHORIZED;
use super::*;
use crate::http::standin;

const GOVINFO: &str = r#"{"count":3717,"offsetMark":"AoE/abc","results":[
{"title":"Public Law 118-5","packageId":"PLAW-118-5","granuleId":"PLAW-118-5","lastModified":"2024-04-01T00:00:00Z","governmentAuthor":["Congress","House of Representatives"],"dateIssued":"2024-03-23","collectionCode":"PLAW","download":{"pdfLink":"https://api.govinfo.gov/packages/PLAW-118-5/pdf/PLAW-118-5"}},
{"title":"Hearing: Hypersonics","packageId":"CHRG-118hhrg","granuleId":"CHRG-118hhrg","dateIssued":"2024-06-01","collectionCode":"CHRG","download":{}}
]}"#;

#[tokio::test]
async fn govinfo_documents_are_shown_with_the_address_that_needs_no_key() {
	let (base, seen) = standin::serve(vec![
		standin::route("/govinfo", 200, "application/json", GOVINFO),
		standin::route(
			"/govinfo-busy",
			429,
			"application/json",
			r#"{"error":{"code":"OVER_RATE_LIMIT","message":"You have exceeded your rate limit for FAKEGOVKEY0123456789"}}"#,
		),
		standin::route(
			"/govinfo-unauthorized",
			403,
			"application/json",
			UNAUTHORIZED,
		),
	]);
	let args = GovinfoSearchArgs {
		query: "hypersonic".to_string(),
		collection: Some("plaw".to_string()),
		limit: Some(2),
	};
	let found = govinfo_search_in(
		&args,
		&Endpoints {
			govinfo: format!("{base}/govinfo"),
			..Endpoints::live()
		},
		&Keys::default(),
	)
	.await
	.unwrap();
	for said in [
		"govinfo_search: \"hypersonic\" in collection PLAW · GovInfo · asked ",
		"with the demo key, which is slow and limited · GovInfo counts 3717 · 2 shown, most recently published first\n",
		"1. PLAW-118-5 · 2024-03-23 · PLAW · Public Law 118-5 · Congress; House of Representatives\n   https://www.govinfo.gov/content/pkg/PLAW-118-5/pdf/PLAW-118-5.pdf\n",
		"2. CHRG-118hhrg · 2024-06-01 · CHRG · Hearing: Hypersonics\n   https://www.govinfo.gov/content/pkg/CHRG-118hhrg/pdf/CHRG-118hhrg.pdf\n",
	] {
		assert!(found.contains(said), "missing {said:?} in\n{found}");
	}
	let asked = seen.lock().unwrap().clone();
	assert!(
		asked[0].starts_with("POST /govinfo?api_key=DEMO_KEY HTTP/1.1 | "),
		"{asked:?}"
	);
	for sent in [
		"\"query\":\"collection:PLAW hypersonic\"",
		"\"pageSize\":2",
		"\"field\":\"publishdate\"",
	] {
		assert!(asked[0].contains(sent), "not sent: {sent} in {asked:?}");
	}

	let keys = Keys {
		api_data_gov: Some("FAKEGOVKEY0123456789".to_string()),
		..Keys::default()
	};
	let busy = govinfo_search_in(
		&GovinfoSearchArgs {
			query: "hypersonic".to_string(),
			collection: None,
			limit: None,
		},
		&Endpoints {
			govinfo: format!("{base}/govinfo-busy"),
			..Endpoints::live()
		},
		&keys,
	)
	.await
	.expect_err("limited")
	.to_string();
	assert!(
		busy.contains("GovInfo is limiting the `api_data_gov` key"),
		"{busy}"
	);
	assert!(!busy.contains("FAKEGOVKEY"), "{busy}");

	let refused = govinfo_search_in(
		&GovinfoSearchArgs {
			query: "hypersonic".to_string(),
			collection: None,
			limit: None,
		},
		&Endpoints {
			govinfo: format!("{base}/govinfo-unauthorized"),
			..Endpoints::live()
		},
		&keys,
	)
	.await
	.expect_err("unauthorized")
	.to_string();
	assert!(
		refused.contains(
			"GovInfo would not take the `api_data_gov` key (403, the key is not \
							 authorized for this API)"
		),
		"{refused}"
	);
	assert!(!refused.contains("FAKEGOVKEY"), "{refused}");
}

#[tokio::test]
async fn a_sort_the_source_does_not_take_is_asked_again_without() {
	let (base, seen) = standin::serve(vec![standin::route(
		"/govinfo-bad-sort",
		500,
		"application/json",
		r#"{"message":"Oops, Something went wrong"}"#,
	)]);
	let url = format!("{base}/govinfo-bad-sort?api_key=DEMO_KEY");
	let send = |url: String, body: Value| -> Sending {
		Box::pin(async move { post(&url, &body).await })
	};
	let found = govinfo_search_with(
		&GovinfoSearchArgs {
			query: "hypersonic".to_string(),
			collection: None,
			limit: Some(2),
		},
		&url,
		&Keys::default(),
		&send,
	)
	.await;
	// The second ask was as plain as the first was sorted, and it failed the same way.
	let refused = found.expect_err("the source is down");
	assert!(refused.to_string().contains("answered 500"), "{refused}");
	assert!(!refused.to_string().contains("DEMO_KEY"), "{refused}");
	let asked = seen.lock().unwrap().clone();
	assert_eq!(asked.len(), 2, "{asked:?}");
	assert!(asked[0].contains("\"sorts\""), "{asked:?}");
	assert!(!asked[1].contains("sorts"), "{asked:?}");
}

#[tokio::test]
async fn a_collection_that_narrows_to_nothing_is_asked_again_over_every_collection() {
	let keys = Keys::default();
	let send = |_: String, body: Value| -> Sending {
		let found = if body["query"]
			.as_str()
			.is_some_and(|query| query.starts_with("collection:"))
		{
			r#"{"count":0,"offsetMark":null,"results":[]}"#
		} else {
			GOVINFO
		};
		Box::pin(async move {
			Ok(http::Answer {
				status: 200,
				final_url: String::new(),
				content_type: "application/json".to_string(),
				body: found.as_bytes().to_vec(),
				truncated: false,
			})
		})
	};
	let found = govinfo_search_with(
		&GovinfoSearchArgs {
			query: "hypersonic".to_string(),
			collection: Some("CRS".to_string()),
			limit: Some(2),
		},
		"https://example.test/govinfo?api_key=DEMO_KEY",
		&keys,
		&send,
	)
	.await
	.unwrap();
	assert!(
		found.contains("govinfo_search: \"hypersonic\" · GovInfo · asked "),
		"{found}"
	);
	assert!(
			found.contains(
				"nothing in collection CRS holds the search; GovInfo counts 3717 in all collections · 2 shown"
			),
			"{found}"
		);
	assert!(
		found.contains("1. PLAW-118-5 · 2024-03-23 · PLAW"),
		"{found}"
	);
}
