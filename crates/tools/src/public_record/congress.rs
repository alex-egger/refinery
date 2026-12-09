//! `congress_search`: the bills of a Congress on congress.gov, matched here on titles because
//! the API's own search did not narrow a list when this was built.

use refinery_base::tool_impl;
use std::time::Duration;

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use super::contract::field;
use super::{
	Endpoints, congress_of, data_gov, day, get, holds_all, http, json_of, key_trouble,
	limit_of, words_of,
};
use crate::osint::cut;
use refinery_base::dotenv::Keys;
use refinery_base::keys::keys;
use refinery_memory::now;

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
		let said = refinery_base::keys::redacted(&String::from_utf8_lossy(&answer.body));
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

tool_impl! {
	CongressSearch {
		name: "congress_search",
		args: CongressSearchArgs,
		description: "Bills of a Congress on congress.gov whose title holds every word asked, most recently updated first, among the 250 most recently updated. Slow and limited under the demo key; set api_data_gov in [keys].",
		parameters: json!({"type":"object","required":["query"],"properties":{
					"query":{"type":"string","description":"Words a bill's title must hold, all of them"},
					"bill_type":{"type":"string","description":"HR, S, HRES, SRES, HJRES, SJRES, HCONRES or SCONRES; any type when omitted"},
					"congress":{"type":"integer","description":"A Congress by number, 110 to the current one, which is the default"},
					"limit":{"type":"integer","description":"How many bills: 1 to 50, 10 by default"}
				}}),
		call: args => congress_search_in(&args, &Endpoints::live(), &keys(), &day(0)).await,
	}
}

#[cfg(test)]
mod tests;
