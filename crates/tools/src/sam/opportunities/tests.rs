use super::super::tests::{
	FAKE, NOW, OPPORTUNITIES, STAMP, asked, at, keyed, opened, opportunities, turn,
};
use super::super::{dates, sam_lookup_in};
use crate::http::standin;
use refinery_memory::{date_of, now, reset_for_tests};

#[tokio::test]
async fn opportunities_are_read_newest_first_and_served_again_from_the_file() {
	let _turn = turn();
	let (base, seen) = standin::serve(vec![standin::route(
		"/opportunities/v2/search",
		200,
		"application/json",
		OPPORTUNITIES,
	)]);
	let (store, _) = opened().await;
	let out = sam_lookup_in(
		&opportunities(Some(" radar "), Some("334511")),
		&at(&base),
		&keyed(),
		store.clone(),
		NOW,
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	let lines: Vec<&str> = out.lines().collect();
	assert_eq!(
		lines[0],
		format!(
			"sam_lookup: opportunities whose title holds \"radar\", NAICS 334511, posted in \
				 the last 30 days · SAM.gov · asked {STAMP}"
		)
	);
	assert_eq!(lines[1], "2 opportunities, newest posted first");
	assert_eq!(
		lines[2],
		"1. AWARD NOTICE RADAR · Award Notice · DEPT OF THE ARMY / U.S. ARMY CONTRACTING \
			 COMMAND / CCA ROCK ISLAND · posted 2026-12-01 · NAICS 334511 · PSC R499 · Total \
			 Small Business Set-Aside · awarded to TEST RANGE LLC for $800,620 on 2026-11-30 · \
			 https://sam.gov/opp/ffff5555eeee4444dddd3333cccc2222/view"
	);
	assert_eq!(
		lines[3],
		"2. RADAR REPAIR KIT · Combined Synopsis/Solicitation · DEFENSE LOGISTICS AGENCY / \
			 DLA AVIATION / DLA AVIATION PHILADELPHIA · posted 2026-11-20 · closes \
			 2026-12-18 17:00 · NAICS 334511 · PSC J015 · performed in Philadelphia, PA · \
			 https://sam.gov/opp/aaaa1111bbbb2222cccc3333dddd4444/view"
	);
	assert!(
		out.ends_with(
			"call 1 of the 8 kept for a day here, as the key allows about ten. This answer is \
				 kept as [S1]: asked for again within a day, it is served from the file and no \
				 call is spent"
		),
		"{out}"
	);
	assert!(!out.contains(FAKE), "{out}");
	let requests = asked(&seen);
	assert!(
		requests[0].starts_with(
			"GET \
				 /opportunities/v2/search?limit=100&postedFrom=11%2F06%2F2026&postedTo=\
				 12%2F06%2F2026&title=radar&ncode=334511&api_key=FAKESAMKEY0123456789 HTTP/1.1 | "
		),
		"{requests:?}"
	);

	// The same question is answered from the file, and SAM.gov is not asked again.
	let again = sam_lookup_in(
		&opportunities(Some("radar"), Some("334511")),
		&at(&base),
		&keyed(),
		store,
		NOW + 60,
	)
	.await
	.unwrap_or_else(|error| panic!("{error}"));
	// The store stamps a kept answer with the real clock, so the day it names is today's.
	let stamped = now();
	let kept_on = date_of(&stamped).unwrap_or_default();
	assert!(
		again.contains(&format!(
			"asked {} · kept from an answer of {kept_on}, no call spent\n2 opportunities",
			dates::stamp(NOW + 60)
		)) && again.ends_with("the day's count here is 1 of 8 calls"),
		"{again}"
	);
	assert_eq!(asked(&seen).len(), 1);
	reset_for_tests();
}
