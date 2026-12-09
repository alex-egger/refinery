use super::*;
use crate::http::standin;

const SEARCH: &str = r#"{"count":2343,"next":null,"previous":null,"results":[
{"absolute_url":"/opinion/6613686/foo-v-foo/","caseName":"Foo v. Foo","citation":["101 Haw. 235","65 P.3d 182"],"court":"Hawaii Intermediate Court of Appeals","dateFiled":"2003-01-10","docketNumber":"24158","judge":"","status":"Published","opinions":[{"id":6489975,"type":"lead-opinion","snippet":"\nAffirmed in part, reversed in part, vacated and remanded\n"}]},
{"absolute_url":"https://www.courtlistener.com/opinion/105221/brown-v-board-of-education/","caseName":"Brown v. Board of Education","citation":["347 U.S. 483","74 S. Ct. 686"],"court":"Supreme Court of the United States","dateFiled":"1954-05-17","docketNumber":"1","judge":"Warren","status":"Published","opinions":[{"id":1,"type":"lead-opinion","snippet":"<mark>Segregation</mark> of children in public   schools solely on the basis of race deprives children of the minority group"}]}]}"#;

fn cases(
	citation: Option<&str>,
	docket: Option<&str>,
	limit: Option<usize>,
) -> CaseLookupArgs {
	CaseLookupArgs {
		citation: citation.map(str::to_string),
		docket: docket.map(str::to_string),
		limit,
	}
}

#[tokio::test]
async fn a_case_is_searched_by_citation_with_the_token_in_its_header() {
	let (base, seen) = standin::serve(vec![
		standin::route("/search", 200, "application/json", SEARCH),
		standin::route(
			"/unauthorized",
			401,
			"application/json",
			r#"{"detail":"Invalid token"}"#,
		),
	]);
	let (search, unauthorized) = (
		Endpoints {
			courtlistener: format!("{base}/search"),
			..Endpoints::live()
		},
		Endpoints {
			courtlistener: format!("{base}/unauthorized"),
			..Endpoints::live()
		},
	);
	let said = case_lookup_in(
		&cases(Some("347 U.S. 483"), None, None),
		&search,
		&Keys::default(),
	)
	.await
	.expect_err("no token");
	assert!(
		said.to_string().contains(
			"CourtListener needs a token: set `courtlistener` in [keys] in the configuration"
		),
		"{said}"
	);
	let keys = Keys {
		courtlistener: Some("token-123456789".to_string()),
		..Keys::default()
	};
	let out = case_lookup_in(&cases(Some(" 347   U.S. 483 "), None, None), &search, &keys)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.starts_with(
			"case_lookup: 347 U.S. 483 · CourtListener counts 2343 · 2 shown · asked "
		),
		"{out}"
	);
	assert!(
		out.contains(
			"2. Brown v. Board of Education · Supreme Court of the United States · decided \
				 1954-05-17 · Warren · Published · cited 347 U.S. 483; 74 S. Ct. 686\n   \
				 https://www.courtlistener.com/opinion/105221/brown-v-board-of-education/\n   \
				 Segregation of children in public schools solely on the basis of race deprives \
				 children of the minority group\n"
		),
		"{out}"
	);
	assert!(
		out.contains(
			"1. Foo v. Foo · Hawaii Intermediate Court of Appeals · decided 2003-01-10 · \
				 Published · cited 101 Haw. 235; 65 P.3d 182\n   \
				 https://www.courtlistener.com/opinion/6613686/foo-v-foo/\n   Affirmed in part, \
				 reversed in part, vacated and remanded\n"
		),
		"{out}"
	);
	assert!(!out.contains("none of these is cited"), "{out}");
	let seen = seen.lock().unwrap().clone();
	assert!(
		seen.iter()
			.any(|line| line.contains("q=citation%3A%28%22347+U.S.+483%22%29&type=o")),
		"{seen:?}"
	);
	assert!(
		seen.iter()
			.any(|line| line.contains("authorization: Token token-123456789")),
		"{seen:?}"
	);
	// A citation none of the results carries is said to be missing.
	let out = case_lookup_in(&cases(Some("999 U.S. 1"), None, None), &search, &keys)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.contains("none of these is cited as 999 U.S. 1: they are the nearest"),
		"{out}"
	);
	// A docket is asked of its own field.
	let out = case_lookup_in(&cases(None, Some("24158"), Some(1)), &search, &keys)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.starts_with("case_lookup: 24158 · CourtListener counts 2343 · 1 shown · asked "),
		"{out}"
	);
	// A token the source refuses is refused, without the token in what is said.
	let said = case_lookup_in(
		&cases(Some("347 U.S. 483"), None, None),
		&unauthorized,
		&keys,
	)
	.await
	.expect_err("refused");
	let said = said.to_string();
	assert!(said.contains("CourtListener answered 401:"), "{said}");
	assert!(!said.contains("token-123456789"), "{said}");
}

#[tokio::test]
async fn what_cannot_be_looked_up_says_what_to_give() {
	let (base, _seen) = standin::serve(vec![standin::route(
		"/search",
		200,
		"application/json",
		SEARCH,
	)]);
	let endpoints = Endpoints {
		courtlistener: format!("{base}/search"),
		..Endpoints::live()
	};
	let keys = Keys {
		courtlistener: Some("token-123456789".to_string()),
		..Keys::default()
	};
	let both = cases(Some("347 U.S. 483"), Some("21-476"), None);
	assert!(
		refused(&endpoints, &keys, &both)
			.await
			.contains("give `citation` or `docket`, not both")
	);
	let neither = cases(None, None, None);
	assert!(
		refused(&endpoints, &keys, &neither)
			.await
			.contains("give a citation, such as 347 U.S. 483, or a docket number")
	);
	let quoted = cases(Some("347 \"U.S.\" 483"), None, None);
	assert!(
		refused(&endpoints, &keys, &quoted)
			.await
			.contains("at most 100 characters, without quotes")
	);
	let many = cases(None, Some("21-476"), Some(21));
	assert!(
		refused(&endpoints, &keys, &many)
			.await
			.contains("limit must be 1..=20, not 21")
	);
}

/// What `case_lookup` says when it refuses an ask.
async fn refused(endpoints: &Endpoints, keys: &Keys, args: &CaseLookupArgs) -> String {
	case_lookup_in(args, endpoints, keys)
		.await
		.expect_err("refused")
		.to_string()
}
