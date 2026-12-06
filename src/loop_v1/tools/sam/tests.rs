//! Tests for the SAM.gov tool.

use super::*;
use crate::loop_v1::{
	memory::{TAKEN, install_for_tests, reset_for_tests},
	tools::http::standin,
};

/// 2026-12-06T02:03:00Z.
pub(super) const NOW: i64 = 1_796_522_580;
pub(super) const STAMP: &str = "2026-12-06T02:03:00Z";
pub(super) const FAKE: &str = "FAKESAMKEY0123456789";

/// Every test takes its turn: a sibling reading the file another test installed would do so
/// on that test's pool.
pub(super) fn turn() -> std::sync::MutexGuard<'static, ()> {
	TAKEN.lock().unwrap_or_else(|error| error.into_inner())
}

/// A store on a file of its own, and the pool it is on, so that a test can change a row.
pub(super) async fn opened() -> (Option<Arc<Store>>, sqlx::SqlitePool) {
	let pool = sqlx::sqlite::SqlitePoolOptions::new()
		.max_connections(1)
		.connect("sqlite::memory:")
		.await
		.unwrap();
	crate::loop_v1::memory::MIGRATOR.run(&pool).await.unwrap();
	let store = Arc::new(Store::on(pool.clone(), "/work/app"));
	install_for_tests(Arc::clone(&store));
	(Some(store), pool)
}

pub(super) fn keyed() -> Keys {
	Keys {
		sam_gov: Some(FAKE.to_string()),
		..Keys::default()
	}
}

pub(super) fn at(base: &str) -> Endpoints {
	Endpoints {
		sam: base.to_string(),
	}
}

pub(super) fn asked(seen: &standin::Seen) -> Vec<String> {
	seen.lock()
		.unwrap_or_else(|error| error.into_inner())
		.clone()
}

pub(super) fn opportunities(query: Option<&str>, naics: Option<&str>) -> SamLookupArgs {
	SamLookupArgs {
		action: "opportunity".to_string(),
		query: query.map(str::to_string),
		naics: naics.map(str::to_string),
		..Default::default()
	}
}

pub(super) const OPPORTUNITIES: &str = r#"{"totalRecords":2,"limit":100,"offset":0,"opportunitiesData":[
{"noticeId":"aaaa1111bbbb2222cccc3333dddd4444","title":"RADAR REPAIR KIT  ","solicitationNumber":" W15QKN-26-R-0001 ","department":"DEFENSE LOGISTICS AGENCY","subTier":"DLA AVIATION","office":"DLA AVIATION PHILADELPHIA","postedDate":"2026-11-20","type":"Combined Synopsis/Solicitation","baseType":"Combined Synopsis/Solicitation","archiveType":"aut","archiveDate":"2026-12-20","typeOfSetAsideDescription":null,"responseDeadLine":"2026-12-18 17:00","naicsCode":"334511","classificationCode":"J015","active":"Yes","placeOfPerformance":{"city":{"code":"PHILADELPHIA","name":"Philadelphia"},"state":{"code":"PA","name":"Pennsylvania"},"country":{"code":"USA","name":"United States"}},"linkToAdditionalInfo":null},
{"noticeId":"ffff5555eeee4444dddd3333cccc2222","title":"AWARD NOTICE RADAR","solicitationNumber":"W15QKN-26-P-0002","department":"DEPT OF THE ARMY","subTier":"U.S. ARMY CONTRACTING COMMAND","office":"CCA ROCK ISLAND","postedDate":"2026-12-01","type":"Award Notice","baseType":"Award Notice","typeOfSetAsideDescription":"Total Small Business Set-Aside","responseDeadLine":null,"naicsCode":"334511","classificationCode":"R499","active":"Yes","award":{"date":"2026-11-30","number":"W523TC26C0001","amount":"800620","awardee":{"name":"TEST RANGE LLC","location":{"city":{"code":"KC","name":"Kansas City"},"state":{"code":"MO","name":"Missouri"},"country":{"code":"USA","name":"United States"}}}}}
]}"#;

#[tokio::test]
async fn without_a_key_nothing_is_asked() {
	let _turn = turn();
	let refused = sam_lookup_in(
		&opportunities(Some("radar"), None),
		&at("http://127.0.0.1:9"),
		&Keys::default(),
		None,
		NOW,
	)
	.await
	.expect_err("no key")
	.to_string();
	assert!(refused.contains(NO_KEY), "{refused}");
}

#[tokio::test]
async fn the_budget_is_kept_and_nothing_is_asked_once_it_is_spent() {
	let _turn = turn();
	let (base, seen) = standin::serve(vec![standin::route(
		"/opportunities/v2/search",
		200,
		"application/json",
		OPPORTUNITIES,
	)]);
	let (store, _) = opened().await;
	store.as_ref().unwrap().spend(KEY, A_DAY).await.unwrap();
	let refused = sam_lookup_in(
		&opportunities(Some("radar"), None),
		&at(&base),
		&keyed(),
		store,
		NOW,
	)
	.await
	.expect_err("spent")
	.to_string();
	assert!(
		refused.contains(
			"SAM.gov: all 8 of the calls kept for a day have been spent. A personal key \
			 allows about ten"
		),
		"{refused}"
	);
	assert!(asked(&seen).is_empty(), "nothing should have been sent");
	reset_for_tests();
}

#[tokio::test]
async fn a_refused_key_is_said_without_the_key_in_it_and_nothing_found_is_counted_too() {
	let _turn = turn();
	let (base, seen) = standin::serve(vec![
		standin::route(
			"/opportunities/v2/search",
			403,
			"application/json",
			r#"{"error":"Invalid API Key FAKESAMKEY0123456789"}"#,
		),
		standin::route(
			"/entity-information/v3/entities",
			404,
			"application/json",
			"{}",
		),
	]);
	let (store, _) = opened().await;
	let refused = sam_lookup_in(
		&opportunities(Some("radar"), None),
		&at(&base),
		&keyed(),
		store.clone(),
		NOW,
	)
	.await
	.expect_err("refused")
	.to_string();
	assert!(
		refused.contains(
			"SAM.gov would not take the `sam_gov` key (answered 403): Invalid \
						  API Key [key]"
		),
		"{refused}"
	);
	assert!(!refused.contains(FAKE), "{refused}");
	// An empty result is a 404, and a finding.
	let none = SamLookupArgs {
		action: "entity".to_string(),
		query: Some("zzzz".to_string()),
		..Default::default()
	};
	let out = sam_lookup_in(&none, &at(&base), &keyed(), store.clone(), NOW)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.contains("\nSAM.gov has no registration under that name or UEI")
			&& out.ends_with(
				"call 2 of the 8 kept for a day here, as the key allows about ten. This \
				 answer is kept as [S1]: asked for again within a day, it is served from the \
				 file and no call is spent"
			),
		"{out}"
	);
	assert_eq!(store.as_ref().unwrap().spent(KEY).await.unwrap(), 2);
	// Asked for again, nothing is said again from the file, and no third call is spent.
	let again = sam_lookup_in(&none, &at(&base), &keyed(), store, NOW + 60)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		again.contains("no call spent")
			&& again.contains("SAM.gov has no registration under that name or UEI"),
		"{again}"
	);
	assert_eq!(asked(&seen).len(), 2);
	reset_for_tests();
}

#[tokio::test]
async fn with_no_file_open_the_answer_is_not_counted_or_kept() {
	let _turn = turn();
	let (base, seen) = standin::serve(vec![standin::route(
		"/opportunities/v2/search",
		200,
		"application/json",
		OPPORTUNITIES,
	)]);
	let out = sam_lookup_in(
		&opportunities(Some("radar"), None),
		&at(&base),
		&keyed(),
		None,
		NOW,
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.ends_with(
			"SAM.gov's public API, with the `sam_gov` key: no memory file is open, so this \
			 call was not counted and the answer was not kept. The key allows about ten \
			 calls a day"
		),
		"{out}"
	);
	assert_eq!(asked(&seen).len(), 1);
}

#[tokio::test]
async fn what_sam_gov_cannot_be_asked_is_said_before_anything_is_sent() {
	let errors = [
		(
			SamLookupArgs::default(),
			"action is opportunity, entity or exclusion, not \"\"",
		),
		(
			SamLookupArgs {
				action: "award".to_string(),
				..Default::default()
			},
			"action is opportunity, entity or exclusion, not \"award\"",
		),
		(
			opportunities(None, None),
			"an opportunity search needs a word of the title",
		),
		(
			opportunities(Some("radar"), Some("33451A")),
			"naics is a code of two to six digits, not \"33451A\"",
		),
		(
			SamLookupArgs {
				psc: Some("TOOLONG".to_string()),
				..opportunities(Some("radar"), None)
			},
			"psc is a code of one to four letters and digits, as J015, not \"TOOLONG\"",
		),
		(
			SamLookupArgs {
				state: Some("Missouri".to_string()),
				..opportunities(Some("radar"), None)
			},
			"state is a state's two letters, as MO, not \"MISSOURI\"",
		),
		(
			SamLookupArgs {
				notice_type: Some("k,x".to_string()),
				..opportunities(Some("radar"), None)
			},
			"notice_type is letters from k, o, p, s, r, a, u, g and i, as k,o, not \"x\"",
		),
		(
			SamLookupArgs {
				days: Some(400),
				..opportunities(Some("radar"), None)
			},
			"days is 1..=366, not 400",
		),
		(
			SamLookupArgs {
				limit: Some(51),
				..opportunities(Some("radar"), None)
			},
			"limit is 1..=50, not 51",
		),
		(
			SamLookupArgs {
				action: "entity".to_string(),
				query: Some("   ".to_string()),
				..Default::default()
			},
			"an entity search needs a UEI or part of a name in query",
		),
	];
	for (args, said) in errors {
		let refused = sam_lookup_in(&args, &at("http://127.0.0.1:9"), &keyed(), None, NOW)
			.await
			.expect_err("refused")
			.to_string();
		assert!(refused.contains(said), "{said:?} against {refused}");
	}
}

#[test]
fn days_and_amounts_are_read_as_sam_gov_writes_them() {
	assert_eq!(slash_day(NOW), "12/06/2026");
	assert_eq!(iso_day("03-13-2015"), "2015-03-13");
	assert_eq!(iso_day("2018-05-04"), "2018-05-04");
	assert_eq!(money("800620"), "$800,620");
	assert_eq!(money(""), "");
	assert!(is_uei("ZQGGHJH74DW7"));
	assert!(!is_uei("lockheed"));
}

/// Live smoke, run by hand. Without a key it says so; with one in the environment
/// (`SAM_GOV_API_KEY`), it spends one of the day's calls: `cargo test --locked -- --ignored
/// live_sam_lookup --nocapture`
#[tokio::test]
#[ignore = "makes a real request, and spends one of a key's daily calls"]
async fn live_sam_lookup() {
	let started = std::time::Instant::now();
	let out = sam_lookup_in(
		&SamLookupArgs {
			action: "opportunity".to_string(),
			query: Some("radar".to_string()),
			naics: Some("334511".to_string()),
			limit: Some(3),
			..Default::default()
		},
		&Endpoints::live(),
		&crate::loop_v1::keys::keys(),
		None,
		unix_now(),
	)
	.await
	.unwrap_or_else(|error| format!("(not answered) {error}"));
	eprintln!("--- SAM.gov, {:?}\n{out}", started.elapsed());
}
