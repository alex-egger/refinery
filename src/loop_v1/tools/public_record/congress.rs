//! `congress_search`: the bills of a Congress on congress.gov, matched here on titles because
//! the API's own search did not narrow a list when this was built.

use std::time::Duration;

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::contract::field;
use super::{
	Endpoints, congress_of, data_gov, day, get, holds_all, http, json_of, key_trouble,
	limit_of, words_of,
};
use crate::loop_v1::tools::osint::cut;
use crate::loop_v1::{dotenv::Keys, keys::keys, memory::now};

#[derive(Debug, Clone, Deserialize)]
pub struct CongressSearchArgs {
	/// Words that a bill's title must hold, all of them.
	pub query: String,
	/// A bill type as congress.gov writes it: HR, S, HRES, SRES, HJRES, SJRES, HCONRES or
	/// SCONRES. Any type when omitted.
	pub bill_type: Option<String>,
	/// A Congress by number, 110 to the current one, which is the default.
	pub congress: Option<u16>,
	/// How many bills, most recently updated first: 1 to 50, 10 by default.
	pub limit: Option<usize>,
}

/// The most bills one page holds, and so the most whose titles are matched.
const PAGE: usize = 250;
/// The first Congress the API lists.
const FIRST_CONGRESS: u16 = 110;

/// The bill types whose page on congress.gov has a fixed address, and the words in it.
const BILL_TYPES: [(&str, &str); 8] = [
	("HR", "house-bill"),
	("S", "senate-bill"),
	("HRES", "house-resolution"),
	("SRES", "senate-resolution"),
	("HJRES", "house-joint-resolution"),
	("SJRES", "senate-joint-resolution"),
	("HCONRES", "house-concurrent-resolution"),
	("SCONRES", "senate-concurrent-resolution"),
];

/// A bill's page on congress.gov, for the types that have a fixed address.
fn bill_page(bill: &Value, congress: u16) -> String {
	let number = field(bill, "number");
	let slug = BILL_TYPES
		.iter()
		.find(|(kind, _)| *kind == field(bill, "type").as_str())
		.map(|(_, slug)| *slug);
	match slug {
		Some(slug) if !number.is_empty() => {
			format!("https://www.congress.gov/bill/{congress}th-congress/{slug}/{number}")
		}
		// A type without a fixed address: what the API itself gives.
		_ => field(bill, "url"),
	}
}

pub async fn congress_search_in(
	args: &CongressSearchArgs,
	endpoints: &Endpoints,
	keys: &Keys,
	today: &str,
) -> Result<String, ToolExecutionError> {
	let current = congress_of(today)
		.ok_or_else(|| ToolExecutionError::other("today has no Congress"))?;
	let congress = match args.congress {
		None => current,
		Some(congress) if (FIRST_CONGRESS..=current + 1).contains(&congress) => congress,
		Some(congress) => {
			return Err(ToolExecutionError::other(format!(
				"congress must be a number from {FIRST_CONGRESS} to {}, not {congress}",
				current + 1
			)));
		}
	};
	let limit = limit_of(args.limit)?;
	let words = words_of(&args.query);
	if words.is_empty() {
		return Err(ToolExecutionError::other(
			"query needs a word of two letters or more",
		));
	}
	let bill_type = args
		.bill_type
		.as_deref()
		.map(str::trim)
		.unwrap_or_default()
		.to_uppercase();
	if !bill_type.is_empty() && !BILL_TYPES.iter().any(|(kind, _)| *kind == bill_type) {
		return Err(ToolExecutionError::other(format!(
			"bill_type is one of HR, S, HRES, SRES, HJRES, SJRES, HCONRES and SCONRES, not {:?}",
			args.bill_type.as_deref().unwrap_or_default()
		)));
	}

	let (key, how) = data_gov(keys);
	let url = format!(
		"{}/{congress}?sort=updateDate+desc&limit={PAGE}&format=json&api_key={key}",
		endpoints.congress
	);
	let answer = match get(&url, true).await {
		Ok(answer) => answer,
		Err(_) => {
			// The API drops a connection now and then: one more try, after a moment.
			tokio::time::sleep(Duration::from_secs(3)).await;
			get(&url, true).await?
		}
	};
	if !answer.ok() {
		// A source that refuses sometimes says the key back.
		let said = crate::loop_v1::keys::redacted(&String::from_utf8_lossy(&answer.body));
		let own = keys.get("api_data_gov").is_some();
		if let Some(trouble) = key_trouble("congress.gov", how, own, answer.status, &said) {
			return Err(ToolExecutionError::other(trouble));
		}
		return Err(http::refused(&answer));
	}
	let found = json_of(&answer)?;
	let bills = found
		.as_object()
		.and_then(|object| object.values().find(|value| value.is_array()))
		.and_then(Value::as_array)
		.cloned()
		.unwrap_or_default();
	let listed = found["pagination"]["count"]
		.as_u64()
		.unwrap_or(bills.len() as u64);

	let hits: Vec<&Value> = bills
		.iter()
		.filter(|bill| bill_type.is_empty() || field(bill, "type") == bill_type)
		.filter(|bill| holds_all(&field(bill, "title"), &words))
		.take(limit)
		.collect();

	let mut out = format!(
		"congress_search: {:?}{} · the {congress} Congress · asked {} · with {how}\n",
		args.query,
		if bill_type.is_empty() {
			String::new()
		} else {
			format!(" · {bill_type}")
		},
		now()
	);
	for (at, bill) in hits.iter().enumerate() {
		let action = &bill["latestAction"];
		out.push_str(&format!(
			"{}. {} {} · introduced {} · updated {} · {}\n   last action {}: {}\n   {}\n",
			at + 1,
			field(bill, "type"),
			field(bill, "number"),
			field(bill, "introducedDate"),
			field(bill, "updateDate"),
			field(bill, "title"),
			field(action, "actionDate"),
			cut(&field(action, "text"), 200),
			bill_page(bill, congress),
		));
	}
	if hits.is_empty() {
		out.push_str(&format!(
			"none of the {} most recently updated bills{} holds every word in its title\n",
			bills.len().min(PAGE),
			if bill_type.is_empty() {
				String::new()
			} else {
				format!(" of type {bill_type}")
			},
		));
	}
	out.push_str(&format!(
		"{} of the {} most recently updated bills{} hold every word, of {listed} the API lists for this Congress · the API's own search did not narrow the list when this was built, so titles were matched here · a bill by its number is at https://www.congress.gov/bill/{congress}th-congress/house-bill/NUMBER, with the type's own words in place of house-bill\n",
		hits.len(),
		bills.len().min(PAGE),
		if bill_type.is_empty() { String::new() } else { format!(" of type {bill_type}") },
	));
	Ok(out)
}

pub struct CongressSearch;

impl Tool for CongressSearch {
	const NAME: &'static str = "congress_search";
	type Error = ToolExecutionError;
	type Args = CongressSearchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Bills of a Congress on congress.gov whose title holds every word asked, most recently updated first, among the 250 most recently updated. Slow and limited under the demo key; set api_data_gov in [keys].".to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["query"],"properties":{
			"query":{"type":"string","description":"Words a bill's title must hold, all of them"},
			"bill_type":{"type":"string","description":"HR, S, HRES, SRES, HJRES, SJRES, HCONRES or SCONRES; any type when omitted"},
			"congress":{"type":"integer","description":"A Congress by number, 110 to the current one, which is the default"},
			"limit":{"type":"integer","description":"How many bills: 1 to 50, 10 by default"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		congress_search_in(&args, &Endpoints::live(), &keys(), &day(0)).await
	}
}

#[cfg(test)]
mod tests {
	use super::super::tests::UNAUTHORIZED;
	use super::*;
	use crate::loop_v1::tools::http::standin;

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
			found
				.contains("1 of the 3 most recently updated bills of type HR hold every word"),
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
			let refused =
				congress_search_in(&args, &bills(&base), &Keys::default(), "2026-12-05")
					.await
					.expect_err("refused");
			assert!(refused.to_string().contains(wrong), "{refused}");
		}
		assert!(seen.lock().unwrap().is_empty(), "nothing was asked");
	}
}
