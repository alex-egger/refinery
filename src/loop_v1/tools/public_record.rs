//! The public record: federal awards, bills, the documents the Government Publishing Office
//! keeps, the Congressional Research Service's reports, a public company's filings at the SEC,
//! and a court case through CourtListener.
//!
//! Each tool reads what a public source published, says which source and when, and ends with
//! the address to fetch for a citation. Where a source's own search did not narrow a list when
//! this was built, the match is made here on titles, and the answer says so.

use std::{
	future::Future,
	path::Path,
	pin::Pin,
	sync::Arc,
	time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;
use url::Url;

use super::{
	http,
	kept::{Kept, Spec, cache_dir},
	osint::cut,
	osint_lookup::under,
};
use crate::loop_v1::{dotenv::Keys, keys::keys, memory::now};

/// How long an answer from these sources may take. The Congress API under its demo key has
/// taken the better part of a minute.
const PATIENCE: Duration = Duration::from_secs(75);
/// The most any one tool shows.
const MAX_SHOWN: usize = 50;
const DEMO_KEY: &str = "DEMO_KEY";

// ---------------------------------------------------------------------------------------
// Days
// ---------------------------------------------------------------------------------------

/// The day as `YYYY-MM-DD`, `before` days before today.
fn day(before: u32) -> String {
	let secs = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|passed| passed.as_secs() as i64)
		.unwrap_or(0)
		- i64::from(before) * 86_400;
	civil(secs.div_euclid(86_400))
}

/// A day since the epoch as `YYYY-MM-DD`. Howard Hinnant's, from the calendar.
fn civil(days: i64) -> String {
	let z = days + 719_468;
	let era = z.div_euclid(146_097);
	let doe = z.rem_euclid(146_097);
	let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
	let y = yoe + era * 400;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let d = doy - (153 * mp + 2) / 5 + 1;
	let m = if mp < 10 { mp + 3 } else { mp - 9 };
	let y = if m <= 2 { y + 1 } else { y };
	format!("{y:04}-{m:02}-{d:02}")
}

/// The Congress in session on a day: the 119th in 2025 and 2026.
fn congress_of(day: &str) -> Option<u16> {
	let year: i64 = day.get(..4)?.parse().ok()?;
	u16::try_from((year - 1789) / 2 + 1).ok()
}

/// The words of an ask, in small letters, without the ones too short to mean anything.
pub(super) fn words_of(text: &str) -> Vec<String> {
	text.to_lowercase()
		.split(|c: char| !c.is_alphanumeric())
		.filter(|word| word.chars().count() >= 2)
		.map(str::to_string)
		.collect()
}

pub(super) fn holds_all(text: &str, words: &[String]) -> bool {
	let text = text.to_lowercase();
	words.iter().all(|word| text.contains(word.as_str()))
}

/// `1..=50`, `10` by default.
pub(super) fn limit_of(limit: Option<usize>) -> Result<usize, ToolExecutionError> {
	limit_of_between(limit, MAX_SHOWN)
}

fn limit_of_between(limit: Option<usize>, max: usize) -> Result<usize, ToolExecutionError> {
	match limit {
		None => Ok(10),
		Some(limit) if (1..=max).contains(&limit) => Ok(limit),
		Some(limit) => Err(ToolExecutionError::other(format!(
			"limit must be 1..={max}, not {limit}"
		))),
	}
}

/// An error with no key in it: a source's message sometimes repeats the address asked, key
/// and all.
fn clean(error: ToolExecutionError) -> ToolExecutionError {
	ToolExecutionError::other(crate::loop_v1::keys::redacted(&error.to_string()))
}

/// One GET, with the patience these sources need.
async fn get(url: &str, http1: bool) -> Result<http::Answer, ToolExecutionError> {
	let mut builder = http::builder()?.timeout(PATIENCE);
	if http1 {
		// The Congress API has hung on HTTP/2 here and answered on HTTP/1.1.
		builder = builder.http1_only();
	}
	let client = builder
		.build()
		.map_err(|e| ToolExecutionError::other(format!("HTTP client setup failed: {e}")))?;
	http::read(
		http::send(client.get(url), "application/json")
			.await
			.map_err(clean)?,
		http::CAP,
	)
	.await
	.map_err(clean)
}

/// One POST with a JSON body.
async fn post(url: &str, body: &Value) -> Result<http::Answer, ToolExecutionError> {
	let client = http::builder()?
		.timeout(PATIENCE)
		.build()
		.map_err(|e| ToolExecutionError::other(format!("HTTP client setup failed: {e}")))?;
	http::read(
		http::send(client.post(url).json(body), "application/json")
			.await
			.map_err(clean)?,
		http::CAP,
	)
	.await
	.map_err(clean)
}

/// What a source answered, as JSON.
fn json_of(answer: &http::Answer) -> Result<Value, ToolExecutionError> {
	serde_json::from_slice(&answer.body).map_err(|_| {
		ToolExecutionError::other("the source did not answer JSON as it was asked")
	})
}

/// The key for the two APIs that api.data.gov serves, and how the answer names it.
fn data_gov(keys: &Keys) -> (String, &'static str) {
	match keys.get("api_data_gov") {
		Some(key) => (key.to_string(), "the `api_data_gov` key"),
		None => (
			DEMO_KEY.to_string(),
			"the demo key, which is slow and limited",
		),
	}
}

/// What api.data.gov says of a key it will not take, with what to do about it. `None` when the
/// refusal is about something else. The shared demo key, past its limit, has answered both ways
/// from this machine: told to wait, and refused as unauthorized.
fn key_trouble(
	service: &str,
	how: &str,
	own: bool,
	status: u16,
	body: &str,
) -> Option<String> {
	if status == 429 || body.contains("OVER_RATE_LIMIT") {
		return Some(format!(
			"{service} is limiting {how}: wait a while, or set `api_data_gov` in [keys]"
		));
	}
	let unknown = status == 403
		&& (body.contains("API_KEY_UNAUTHORIZED") || body.contains("API_KEY_INVALID"));
	if !unknown {
		return None;
	}
	let advice = if own {
		"check at api.data.gov that the key is signed in to this API"
	} else {
		"the shared demo key is spent or paused for now, so wait a while, or set `api_data_gov` in [keys]"
	};
	Some(format!(
		"{service} would not take {how} (403, the key is not authorized for this API): {advice}"
	))
}

// ---------------------------------------------------------------------------------------
// contract_lookup
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct ContractLookupArgs {
	/// A recipient's name as USAspending has it. Part of the name is enough.
	pub recipient: Option<String>,
	/// An awarding agency by its name at either tier, as USAspending writes it:
	/// `Department of Defense` or `Department of the Navy`.
	pub agency: Option<String>,
	/// A NAICS code, two to six digits.
	pub naics: Option<String>,
	/// A federal fiscal year, 2008 or later. The default is the last 365 days.
	pub year: Option<u16>,
	/// How many awards, largest first: 1 to 50, 10 by default.
	pub limit: Option<usize>,
}

/// The window asked of USAspending: a fiscal year, or the last 365 days. A fiscal year that has
/// not ended is cut at today.
fn window(year: Option<u16>, today: &str) -> Result<(String, String), String> {
	let Some(year) = year else {
		return Ok((day(365), today.to_string()));
	};
	if year < 2008 || format!("{}-10-01", year - 1).as_str() > today {
		return Err(format!(
			"year must be a fiscal year from 2008 to this one, not {year}"
		));
	}
	let start = format!("{}-10-01", year - 1);
	let end = format!("{year}-09-30");
	Ok((start, end.min(today.to_string())))
}

/// A dollar amount as a reader wants it: dollars, grouped, no cents.
fn money(amount: &Value) -> String {
	let Some(amount) = amount.as_f64() else {
		return "no amount".to_string();
	};
	let digits = amount.abs().round() as i128;
	let sign = if amount < 0.0 { "-" } else { "" };
	let digits = digits.abs().to_string();
	let mut grouped = String::new();
	for (at, digit) in digits.chars().enumerate() {
		if at > 0 && (digits.len() - at).is_multiple_of(3) {
			grouped.push(',');
		}
		grouped.push(digit);
	}
	format!("{sign}${grouped}")
}

fn field(value: &Value, name: &str) -> String {
	value[name].as_str().unwrap_or_default().trim().to_string()
}

pub(crate) async fn contract_lookup_in(
	args: &ContractLookupArgs,
	endpoints: &Endpoints,
	today: &str,
) -> Result<String, ToolExecutionError> {
	let recipient = args.recipient.as_deref().map(str::trim).unwrap_or_default();
	let agency = args.agency.as_deref().map(str::trim).unwrap_or_default();
	let naics = args.naics.as_deref().map(str::trim).unwrap_or_default();
	if !naics.is_empty()
		&& (!(2..=6).contains(&naics.len()) || !naics.chars().all(|c| c.is_ascii_digit()))
	{
		return Err(ToolExecutionError::other(format!(
			"naics must be a code of two to six digits, not {naics:?}"
		)));
	}
	let (start, end) = window(args.year, today).map_err(ToolExecutionError::other)?;
	let limit = limit_of(args.limit)?;

	let mut filters = json!({
		// Contracts, orders and their definitive contracts: assistance is not this tool's.
		"award_type_codes": ["A", "B", "C", "D"],
		"time_period": [{"start_date": start, "end_date": end}],
	});
	if !recipient.is_empty() {
		filters["recipient_search_text"] = json!([recipient]);
	}
	if !agency.is_empty() {
		// An agency is a top tier for some awards and under one for others: both are asked.
		filters["agencies"] = json!([
			{"type": "awarding", "tier": "toptier", "name": agency},
			{"type": "awarding", "tier": "subtier", "name": agency},
		]);
	}
	if !naics.is_empty() {
		filters["naics_codes"] = json!([naics]);
	}
	let body = json!({
		"filters": filters,
		"fields": [
			"Award ID", "Recipient Name", "Award Amount", "Description",
			"Start Date", "End Date", "Awarding Agency", "Awarding Sub Agency", "NAICS",
		],
		"limit": limit,
		"page": 1,
		// Largest first. A sort must be among the fields asked for.
		"sort": "Award Amount",
		"order": "desc",
	});
	let answer = post(&endpoints.usaspending, &body).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	let found = json_of(&answer)?;
	let results = found["results"].as_array().cloned().unwrap_or_default();
	let mut more = found["page_metadata"]["hasNext"] == Value::Bool(true);

	let mut asked = Vec::new();
	for (what, value) in [
		("recipient", recipient),
		("agency", agency),
		("NAICS", naics),
	] {
		if !value.is_empty() {
			asked.push(format!("{what} {value:?}"));
		}
	}
	asked.push(if args.year.is_some() {
		format!("fiscal year {}", args.year.unwrap_or_default())
	} else {
		"the last 365 days".to_string()
	});
	let mut out = format!(
		"contract_lookup: {} · USAspending · asked {}\n",
		asked.join(" · "),
		now()
	);
	for (at, award) in results.iter().enumerate() {
		let naics = &award["NAICS"];
		let naics = if naics.is_object() {
			format!(
				" · NAICS {} {}",
				field(naics, "code"),
				field(naics, "description")
			)
		} else {
			String::new()
		};
		let dates = [field(award, "Start Date"), field(award, "End Date")];
		let dates = if dates.iter().any(|date| !date.is_empty()) {
			format!(" · {} → {}", dates[0], dates[1])
		} else {
			String::new()
		};
		let description = field(award, "Description");
		let description = if description.is_empty() {
			String::new()
		} else {
			format!(" · {}", cut(&description, 160))
		};
		let page = field(award, "generated_internal_id");
		out.push_str(&format!(
			"{}. {} · {} · {}{}\n   {}{}{}{}\n",
			at + 1,
			field(award, "Award ID"),
			field(award, "Recipient Name"),
			money(&award["Award Amount"]),
			dates,
			[
				field(award, "Awarding Agency"),
				field(award, "Awarding Sub Agency")
			]
			.iter()
			.filter(|part| !part.is_empty())
			.cloned()
			.collect::<Vec<_>>()
			.join(", "),
			naics,
			description,
			if page.is_empty() {
				String::new()
			} else {
				format!(" · https://www.usaspending.gov/award/{page}")
			},
		));
	}
	if results.is_empty() {
		out.push_str("no award in the window\n");
	}
	more &= !results.is_empty();
	out.push_str(&format!(
		"{} award(s), largest first{} · contracts and orders only, award types A to D: grants and other assistance are not in this answer · the window {} to {} is by action date{} · a description is what the agency typed\n",
		results.len(),
		if more { ", and there are more" } else { "" },
		start,
		end,
		if args.year.is_some() && end != format!("{}-09-30", args.year.unwrap_or_default()) {
			", cut at today because the fiscal year has not ended"
		} else {
			""
		},
	));
	out.push_str("when an award has no page above, its Award ID can be searched at https://www.usaspending.gov\n");
	Ok(out)
}

pub struct ContractLookup;

impl Tool for ContractLookup {
	const NAME: &'static str = "contract_lookup";
	type Error = ToolExecutionError;
	type Args = ContractLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"US federal contract awards from USAspending: by recipient, awarding agency or NAICS code, in a fiscal year or the last 365 days, largest first. Contracts and orders only. Awards are as agencies reported them, and the window is by action date.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"recipient":{"type":"string","description":"A recipient's name as USAspending has it; part of it is enough"},
			"agency":{"type":"string","description":"An awarding agency by its name at either tier, as USAspending writes it, such as Department of the Navy"},
			"naics":{"type":"string","description":"A NAICS code, two to six digits, such as 336411"},
			"year":{"type":"integer","description":"A federal fiscal year from 2008 on, 2026 for October 2025 to September 2026; the last 365 days when omitted"},
			"limit":{"type":"integer","description":"How many awards, largest first: 1 to 50, 10 by default"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		contract_lookup_in(&args, &Endpoints::live(), &day(0)).await
	}
}

// ---------------------------------------------------------------------------------------
// congress_search
// ---------------------------------------------------------------------------------------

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

pub(crate) async fn congress_search_in(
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

// ---------------------------------------------------------------------------------------
// govinfo_search
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct GovinfoSearchArgs {
	/// The search as GovInfo takes it: words, a phrase in quotes, or its own field filters.
	pub query: String,
	/// A collection's code, narrowing the search to it: PLAW, BILLS, FR, CRS, CHRG, AUTH.
	pub collection: Option<String>,
	/// How many documents, most recently published first: 1 to 50, 10 by default.
	pub limit: Option<usize>,
}

/// One request as GovInfo takes it: the address and the body are the future's own. `Send`,
/// so that a test can stand in for the source.
type Sending = Pin<Box<dyn Future<Output = Result<http::Answer, ToolExecutionError>> + Send>>;

/// The body of a search: a page of results from the first, newest published first.
fn govinfo_body(query: &str, page_size: usize) -> Value {
	json!({
		"query": query,
		"pageSize": page_size,
		"offsetMark": "*",
		"sorts": [{"field": "publishdate", "sortOrder": "DESC"}],
	})
}

/// What came back, or the error of the last ask. A sort GovInfo does not take is asked again
/// without one: the source does not say why a request fails.
async fn asked(
	send: &impl Fn(String, Value) -> Sending,
	url: &str,
	query: &str,
	page_size: usize,
) -> Result<http::Answer, ToolExecutionError> {
	let sorted = govinfo_body(query, page_size);
	let Ok(answer) = send(url.to_string(), sorted).await else {
		// A connection that dropped is one more try, without the sort.
		return send(url.to_string(), plain_body(query, page_size)).await;
	};
	if answer.status >= 500 {
		return send(url.to_string(), plain_body(query, page_size)).await;
	}
	Ok(answer)
}

/// The same search, in whatever order the source gives.
fn plain_body(query: &str, page_size: usize) -> Value {
	json!({
		"query": query,
		"pageSize": page_size,
		"offsetMark": "*",
	})
}

pub(crate) async fn govinfo_search_in(
	args: &GovinfoSearchArgs,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let (key, _) = data_gov(keys);
	let url = format!("{}?api_key={key}", endpoints.govinfo);
	let send = |url: String, body: Value| -> Sending {
		Box::pin(async move { post(&url, &body).await })
	};
	govinfo_search_with(args, &url, keys, &send).await
}

async fn govinfo_search_with(
	args: &GovinfoSearchArgs,
	url: &str,
	keys: &Keys,
	send: &impl Fn(String, Value) -> Sending,
) -> Result<String, ToolExecutionError> {
	let query = args.query.trim();
	if query.is_empty() {
		return Err(ToolExecutionError::other("query is empty"));
	}
	let limit = limit_of(args.limit)?;
	let collection = args
		.collection
		.as_deref()
		.map(str::trim)
		.unwrap_or_default()
		.to_uppercase();
	if !collection.is_empty()
		&& (!(2..=8).contains(&collection.chars().count())
			|| !collection
				.chars()
				.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
	{
		return Err(ToolExecutionError::other(format!(
			"collection is a code as GovInfo writes it, such as PLAW or FR, not {:?}",
			args.collection.as_deref().unwrap_or_default()
		)));
	}
	let (_, how) = data_gov(keys);
	let narrowed = if collection.is_empty() {
		query.to_string()
	} else {
		format!("collection:{collection} {query}")
	};
	let answer = asked(send, url, &narrowed, limit).await?;
	if !answer.ok() {
		// A source that refuses sometimes says the key back.
		let said = crate::loop_v1::keys::redacted(&String::from_utf8_lossy(&answer.body));
		let own = keys.get("api_data_gov").is_some();
		if let Some(trouble) = key_trouble("GovInfo", how, own, answer.status, &said) {
			return Err(ToolExecutionError::other(trouble));
		}
		return Err(http::refused(&answer));
	}
	let mut found = json_of(&answer)?;
	// A collection that narrows the search to nothing: asked again over every collection,
	// because a code GovInfo does not know narrows to nothing too.
	let mut widened = false;
	if !collection.is_empty() && found["count"].as_u64().unwrap_or(0) == 0 {
		let every = asked(send, url, query, limit).await?;
		if every.ok()
			&& let Ok(all) = json_of(&every)
		{
			found = all;
			widened = true;
		}
	}
	let results = found["results"].as_array().cloned().unwrap_or_default();
	let count = found["count"].as_u64().unwrap_or(0);
	let counted = if widened {
		format!(
			"nothing in collection {collection} holds the search; GovInfo counts {count} in all collections"
		)
	} else {
		format!("GovInfo counts {count}")
	};

	let mut out = format!(
		"govinfo_search: {:?}{} · GovInfo · asked {} · with {how} · {counted} · {} shown, most recently published first\n",
		args.query,
		if collection.is_empty() || widened {
			String::new()
		} else {
			format!(" in collection {collection}")
		},
		now(),
		results.len(),
	);
	for (at, item) in results.iter().take(limit).enumerate() {
		let authors = item["governmentAuthor"]
			.as_array()
			.map(|authors| {
				authors
					.iter()
					.filter_map(Value::as_str)
					.collect::<Vec<_>>()
					.join("; ")
			})
			.unwrap_or_default();
		let package = field(item, "packageId");
		out.push_str(&format!(
			"{}. {} · {} · {} · {}{}\n   https://www.govinfo.gov/content/pkg/{package}/pdf/{package}.pdf\n",
			at + 1,
			package,
			field(item, "dateIssued"),
			field(item, "collectionCode"),
			field(item, "title"),
			if authors.is_empty() {
				String::new()
			} else {
				format!(" · {authors}")
			},
		));
	}
	if results.is_empty() {
		out.push_str("nothing in GovInfo's index holds the search\n");
	}
	out.push_str("a document is at the address above when GovInfo published it as a PDF; a collection's documents are at https://www.govinfo.gov/app/collection/{code}\n");
	Ok(out)
}

pub struct GovinfoSearch;

impl Tool for GovinfoSearch {
	const NAME: &'static str = "govinfo_search";
	type Error = ToolExecutionError;
	type Args = GovinfoSearchArgs;
	type Output = String;

	fn description(&self) -> String {
		"The Government Publishing Office's documents: public laws, bills, the Federal Register, CRS reports, hearings and more, by keyword and optionally by collection, most recently published first. Limited under the demo key; set api_data_gov in [keys].".to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["query"],"properties":{
			"query":{"type":"string","description":"Words, a phrase in quotes, or a filter as GovInfo takes it, such as publishdate:range(2026-01-01,2026-12-31)"},
			"collection":{"type":"string","description":"A collection's code: PLAW, BILLS, FR, CRS, CHRG, AUTH; all collections when omitted"},
			"limit":{"type":"integer","description":"How many documents: 1 to 50, 10 by default"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		govinfo_search_in(&args, &Endpoints::live(), &keys()).await
	}
}

// ---------------------------------------------------------------------------------------
// crs_search
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct CrsSearchArgs {
	/// Words that a report's title must hold, all of them; or a report's number, such as
	/// R47639 or IF13067.
	pub query: String,
	/// How many reports, newest first: 1 to 50, 10 by default.
	pub limit: Option<usize>,
}

/// One report as EveryCRSReport's index lists it.
struct Report {
	number: String,
	date: String,
	title: String,
}

/// EveryCRSReport's index of the Congressional Research Service's reports.
struct Index {
	reports: Vec<Report>,
	/// The newest date in the index.
	newest: String,
}

/// How the index is read: 7 MB, and it may take its time.
const CRS_READ: Spec = Spec {
	patience: PATIENCE,
	max: 32 * 1024 * 1024,
	accept: "text/csv, */*;q=0.5",
};

static CRS: Kept<Index> = Kept::new();

/// The index's CSV: `number,url,sha1,latestPubDate,title,latestPDF,latestHTML`.
fn crs(text: &str) -> Result<Index, String> {
	let mut reader = csv::ReaderBuilder::new()
		.has_headers(true)
		.flexible(true)
		.from_reader(text.as_bytes());
	let mut reports = Vec::new();
	for record in reader.records() {
		let record =
			record.map_err(|error| format!("the index's CSV could not be read: {error}"))?;
		let cell = |at: usize| record.get(at).unwrap_or_default().trim().to_string();
		reports.push(Report {
			number: cell(0),
			date: cell(3),
			title: cell(4),
		});
	}
	if reports.is_empty() {
		return Err("the index holds no report".to_string());
	}
	let newest = reports
		.iter()
		.map(|report| report.date.as_str())
		.max()
		.unwrap_or_default()
		.to_string();
	Ok(Index { reports, newest })
}

/// The report on congress.gov's own site, by the prefix of its number.
fn crs_pdf(number: &str) -> String {
	let prefix: String = number
		.chars()
		.take_while(|c| c.is_ascii_alphabetic())
		.collect();
	if prefix.is_empty() {
		return String::new();
	}
	format!("https://crsreports.congress.gov/product/pdf/{prefix}/{number}")
}

pub(crate) async fn crs_search_in(
	args: &CrsSearchArgs,
	endpoints: &Endpoints,
	dir: Option<&Path>,
) -> Result<String, ToolExecutionError> {
	let query = args.query.trim();
	if query.is_empty() {
		return Err(ToolExecutionError::other("query is empty"));
	}
	let limit = limit_of(args.limit)?;
	let dir = dir.map_or_else(|| cache_dir("public-record"), Path::to_path_buf);
	let (index, stale) = CRS
		.get(&endpoints.everycrs, &dir.join("crs.csv"), CRS_READ, crs)
		.await?;

	// A report's number finds that report; anything else is matched on titles.
	let number = query.to_uppercase();
	let by_number = index
		.reports
		.iter()
		.find(|report| report.number.eq_ignore_ascii_case(&number));
	let (hits, how) = match by_number {
		Some(report) => (vec![report], "by its number".to_string()),
		None => {
			let words = words_of(query);
			if words.is_empty() {
				return Err(ToolExecutionError::other(
					"query needs a word of two letters or more, or a report's number",
				));
			}
			let mut hits: Vec<&Report> = index
				.reports
				.iter()
				.filter(|report| holds_all(&report.title, &words))
				.collect();
			// A report that was reissued keeps its last date; the newest of those is first.
			hits.sort_by(|a, b| b.date.cmp(&a.date));
			let count = hits.len();
			hits.truncate(limit);
			(
				hits,
				format!("{count} title(s) hold every word, newest first"),
			)
		}
	};

	let mut out = format!(
		"crs_search: {:?} · EveryCRSReport's index of {} reports, newest dated {}{} · asked {}\n",
		args.query,
		index.reports.len(),
		index.newest,
		if stale {
			", a copy older than a day because today's download failed"
		} else {
			""
		},
		now()
	);
	for (at, report) in hits.iter().enumerate() {
		let pdf = crs_pdf(&report.number);
		out.push_str(&format!(
			"{}. {} · {} · {}\n   https://www.everycrsreport.com/reports/{}.html{}\n",
			at + 1,
			report.number,
			report.date,
			report.title,
			report.number,
			if pdf.is_empty() {
				String::new()
			} else {
				format!(" · pdf: {pdf}")
			},
		));
	}
	if by_number.is_none() {
		out.push_str(&format!("{how} · {} shown\n", hits.len()));
	}
	out.push_str("the index's titles were searched, not the reports' texts; CRS itself is at crsreports.congress.gov, which is not read here\n");
	Ok(out)
}

pub struct CrsSearch;

impl Tool for CrsSearch {
	const NAME: &'static str = "crs_search";
	type Error = ToolExecutionError;
	type Args = CrsSearchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Congressional Research Service reports by title, from EveryCRSReport's index of every current report, or one report by its number such as R47639. Titles are searched, not the reports' texts.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["query"],"properties":{
			"query":{"type":"string","description":"Words a report's title must hold, all of them; or a report's number, such as R47639 or IF13067"},
			"limit":{"type":"integer","description":"How many reports, newest first: 1 to 50, 10 by default"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		crs_search_in(&args, &Endpoints::live(), None).await
	}
}

// ---------------------------------------------------------------------------------------
// edgar_filing
// ---------------------------------------------------------------------------------------

/// How long the SEC's list of tickers is held for, in this process.
const TICKERS_FRESH: Duration = Duration::from_secs(86_400);
/// The most filings one answer shows.
const MAX_FILINGS: usize = 100;

#[derive(Debug, Clone, Deserialize)]
pub struct EdgarFilingArgs {
	/// A ticker, a CIK or a company's name as the SEC writes it, such as `AAPL`, `320193` or
	/// `Apple Inc.`.
	pub company: String,
	/// A form, such as `10-K`, `10-Q`, `8-K` or `DEF 14A`. Its amendments too. Every form when
	/// omitted.
	#[serde(default)]
	pub form: Option<String>,
	/// The most filings to show: 20 unless asked, 100 at most.
	#[serde(default)]
	pub limit: Option<usize>,
}

pub struct EdgarFiling;

impl Tool for EdgarFiling {
	const NAME: &'static str = "edgar_filing";
	type Error = ToolExecutionError;
	type Args = EdgarFilingArgs;
	type Output = String;

	fn description(&self) -> String {
		"A US public company's filings at the SEC by ticker, CIK or name: each filing's form, period, date filed and a link to its document. Needs `edgar_contact` in [keys]: the SEC answers a program only when its User-Agent says who to contact."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["company"],"properties":{
			"company":{"type":"string","description":"A ticker, a CIK or a company's name, such as AAPL"},
			"form":{"type":"string","description":"10-K, 10-Q, 8-K, DEF 14A; amendments too. Every form when omitted"},
			"limit":{"type":"integer","description":"The most filings to show; 20 unless asked, 100 at most"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		edgar_filing_in(&args, &Endpoints::live(), &keys()).await
	}
}

/// What the SEC asks a program to say it is, and who to contact. It refuses a request that
/// declares none, so one is refused here first.
fn agent(keys: &Keys) -> Result<String, ToolExecutionError> {
	let contact = keys
		.get("edgar_contact")
		.map(str::trim)
		.filter(|contact| !contact.is_empty())
		.ok_or_else(|| {
			ToolExecutionError::other(
				"the SEC answers a program only when its User-Agent names a contact: set \
				 `edgar_contact` in [keys] in the configuration, as \"Name email@example.com\"",
			)
		})?;
	if contact.chars().count() > 120 || contact.contains(['\n', '\r']) {
		return Err(ToolExecutionError::other(
			"edgar_contact is one line of at most 120 characters",
		));
	}
	Ok(format!("refinery/1 ({contact})"))
}

/// One GET as the declared program.
async fn declared(url: &Url, agent: &str) -> Result<http::Answer, ToolExecutionError> {
	let client = http::builder()?
		.build()
		.map_err(|e| ToolExecutionError::other(format!("HTTP client setup failed: {e}")))?;
	http::read(
		http::send(
			client.get(url.as_str()).header("user-agent", agent),
			"application/json",
		)
		.await
		.map_err(clean)?,
		http::CAP,
	)
	.await
	.map_err(clean)
}

/// Why the SEC did not answer. It limits a program to ten requests a second.
fn edgar_refused(answer: &http::Answer) -> ToolExecutionError {
	if answer.status == 403 || answer.status == 429 {
		return ToolExecutionError::other(format!(
			"the SEC answered {}: {} — it allows a program ten requests a second, and refuses one \
			 whose User-Agent declares no contact (see `edgar_contact` in [keys]); wait a moment \
			 and ask again",
			answer.status,
			crate::loop_v1::keys::redacted(&http::first_words(&answer.body, 120))
		));
	}
	http::refused(answer)
}

/// The SEC's list of tickers, read once a day, kept for the source it was read from.
static TICKERS: Mutex<Option<(String, Instant, Arc<Value>)>> = Mutex::const_new(None);

/// A name as it is compared: lower case, one space between its words.
fn name_key(text: &str) -> String {
	text.to_ascii_lowercase()
		.split_whitespace()
		.collect::<Vec<_>>()
		.join(" ")
}

/// The CIK of the company asked for, and its name in the SEC's list when it has one there: by
/// CIK, by ticker, by its name, or as the one company whose name begins the words asked.
async fn cik_of(
	company: &str,
	endpoints: &Endpoints,
	agent: &str,
) -> Result<(u64, String), ToolExecutionError> {
	let company = company.trim();
	if !company.is_empty()
		&& company.len() <= 10
		&& company.chars().all(|c| c.is_ascii_digit())
	{
		let cik: u64 = company
			.parse()
			.map_err(|_| ToolExecutionError::other("a CIK is at most ten digits"))?;
		return Ok((cik, String::new()));
	}
	let url = under(&endpoints.edgar, "/files/company_tickers.json")?;
	let mut held = TICKERS.lock().await;
	let list = match held.as_mut().filter(|(asked, read_at, _)| {
		*asked == url.as_str() && read_at.elapsed() < TICKERS_FRESH
	}) {
		Some((_, _, list)) => Arc::clone(list),
		None => {
			let answer = declared(&url, agent).await?;
			if !answer.ok() {
				return Err(edgar_refused(&answer));
			}
			let list = Arc::new(json_of(&answer)?);
			*held = Some((url.to_string(), Instant::now(), Arc::clone(&list)));
			list
		}
	};
	let entries = || {
		list.as_object()
			.into_iter()
			.flatten()
			.filter_map(|(_, entry)| {
				Some((
					entry["cik_str"].as_u64()?,
					entry["title"].as_str().unwrap_or("").to_string(),
					entry["ticker"].as_str().unwrap_or("").to_string(),
				))
			})
			.collect::<Vec<_>>()
	};
	let wanted = name_key(company);
	let mut found: Vec<(u64, String)> = entries()
		.into_iter()
		.filter(|(_, title, ticker)| {
			ticker.eq_ignore_ascii_case(company) || name_key(title) == wanted
		})
		.map(|(cik, title, _)| (cik, title))
		.collect();
	if found.is_empty() {
		let begins: Vec<(u64, String)> = entries()
			.into_iter()
			.filter(|(_, title, _)| {
				let title = name_key(title);
				!wanted.is_empty() && title.starts_with(&wanted) && title != wanted
			})
			.map(|(cik, title, _)| (cik, title))
			.collect();
		// More than one begins them, and each is named in the refusal.
		if !begins.is_empty() {
			found = begins;
		}
	}
	let named: Vec<String> = found
		.iter()
		.map(|(cik, title)| format!("{title} ({cik})"))
		.collect();
	match found.as_slice() {
		[(cik, title)] => Ok((*cik, title.clone())),
		[] => Err(ToolExecutionError::other(format!(
			"EDGAR's list of tickers has no {company:?}: give a ticker, a CIK, or a company's \
			 name as the SEC writes it"
		))),
		_ => Err(ToolExecutionError::other(format!(
			"EDGAR's list has more than one company by {company:?}: {}",
			named.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
		))),
	}
}

/// A form as it is compared: upper case, without its spaces and hyphens.
fn form_key(form: &str) -> String {
	form.trim().to_ascii_uppercase().replace([' ', '-'], "")
}

/// One filing of a company's recent list.
struct Filing {
	form: String,
	filed: String,
	period: String,
	accession: String,
	document: String,
}

pub(crate) async fn edgar_filing_in(
	args: &EdgarFilingArgs,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let agent = agent(keys)?;
	let shown = match args.limit {
		None => 20,
		Some(shown) if (1..=MAX_FILINGS).contains(&shown) => shown,
		Some(shown) => {
			return Err(ToolExecutionError::other(format!(
				"limit must be 1..={MAX_FILINGS}, not {shown}"
			)));
		}
	};
	let (cik, _) = cik_of(&args.company, endpoints, &agent).await?;
	let url = under(&endpoints.edgar, &format!("/submissions/CIK{cik:010}.json"))?;
	let answer = declared(&url, &agent).await?;
	if !answer.ok() {
		return Err(edgar_refused(&answer));
	}
	let value = json_of(&answer)?;
	let recent = &value["filings"]["recent"];
	let at = |key: &str, index: usize| {
		recent[key]
			.as_array()
			.and_then(|list| list.get(index))
			.and_then(Value::as_str)
			.unwrap_or("")
			.to_string()
	};
	let wanted = args
		.form
		.as_deref()
		.map(str::trim)
		.filter(|form| !form.is_empty())
		.map(form_key);
	let listed = recent["form"].as_array().map_or(0, Vec::len);
	let filings: Vec<Filing> = (0..listed)
		.filter_map(|index| {
			let form = at("form", index);
			let key = form_key(&form);
			// The form asked for, or one of its amendments, such as 10-K/A.
			let kept = wanted
				.as_ref()
				.is_none_or(|wanted| key == *wanted || key.starts_with(&format!("{wanted}/")));
			kept.then(|| Filing {
				form,
				filed: at("filingDate", index),
				period: at("reportDate", index),
				accession: at("accessionNumber", index),
				document: at("primaryDocument", index),
			})
		})
		.collect();
	let exchanges: Vec<&str> = value["exchanges"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(Value::as_str)
		.collect();
	let (count, shown_count) = (filings.len(), filings.len().min(shown));
	let mut out = format!(
		"edgar_filing: {} · CIK {cik} · {} · {} · incorporated in {} · fiscal year ends {} · asked {} · SEC EDGAR\n",
		value["name"].as_str().unwrap_or(""),
		if exchanges.is_empty() {
			"no exchange named".to_string()
		} else {
			exchanges.join(", ")
		},
		value["sicDescription"].as_str().unwrap_or("no SIC named"),
		value["stateOfIncorporation"].as_str().unwrap_or(""),
		value["fiscalYearEnd"].as_str().unwrap_or(""),
		now()
	);
	// A form is named as the filings spell it, without an amendment's suffix.
	let named = match (&wanted, filings.first()) {
		(None, _) => String::new(),
		(Some(wanted), None) => wanted.clone(),
		(Some(_), Some(first)) => {
			let canonical = first.form.split('/').next().unwrap_or(&first.form);
			format!("{canonical} with its amendments")
		}
	};
	out.push_str(&format!(
		"{}: {count} in the recent filings (about a year of them), the first {shown_count} shown, \
		 the latest filed first\n",
		if named.is_empty() {
			"every form"
		} else {
			&named
		}
	));
	let archive = format!(
		"{}/Archives/edgar/data/{cik}/",
		endpoints.edgar.trim_end_matches('/')
	);
	for (at, filing) in filings.iter().take(shown).enumerate() {
		let document = if filing.document.is_empty() {
			String::new()
		} else {
			format!(
				" · {archive}{}/{}",
				filing.accession.replace('-', ""),
				filing.document
			)
		};
		out.push_str(&format!(
			"{}. {} · period {} · filed {} · {}{}\n",
			at + 1,
			filing.form,
			if filing.period.is_empty() {
				"none named".to_string()
			} else {
				filing.period.clone()
			},
			filing.filed,
			filing.accession,
			document
		));
	}
	if filings.is_empty() {
		out.push_str("nothing to show: the recent filings hold no filing of that form\n");
	}
	out.push_str("a document is linked as EDGAR names it, the filing's primary one; earlier filings are in the files this answer does not read, each under its own address\n");
	Ok(out)
}

// ---------------------------------------------------------------------------------------
// case_lookup
// ---------------------------------------------------------------------------------------

/// The most cases one answer shows.
const MAX_CASES: usize = 20;

#[derive(Debug, Clone, Deserialize)]
pub struct CaseLookupArgs {
	/// A citation, such as `347 U.S. 483` or `410 U.S. 113`.
	#[serde(default)]
	pub citation: Option<String>,
	/// A docket number, such as `21-476` or `1:21-cv-04015`.
	#[serde(default)]
	pub docket: Option<String>,
	/// The most cases to show: 5 unless asked, 20 at most.
	#[serde(default)]
	pub limit: Option<usize>,
}

pub struct CaseLookup;

impl Tool for CaseLookup {
	const NAME: &'static str = "case_lookup";
	type Error = ToolExecutionError;
	type Args = CaseLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"US court cases by citation or docket number through CourtListener's case law search: the court, the date decided, the citations, the judge, and where the opinion begins. Needs a free token in [keys] as `courtlistener`. It does not look up later treatment or say that a case is still good law."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"citation":{"type":"string","description":"A citation, such as 347 U.S. 483"},
			"docket":{"type":"string","description":"A docket number, such as 21-476"},
			"limit":{"type":"integer","description":"The most cases to show; 5 unless asked, 20 at most"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		case_lookup_in(&args, &Endpoints::live(), &keys()).await
	}
}

/// A citation or a docket number as it is compared: one space between its words.
fn spaced(text: &str) -> String {
	text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An address CourtListener gives, which is on its own host when it begins with a slash.
fn case_url(address: &str) -> String {
	if address.starts_with('/') {
		format!("https://www.courtlistener.com{address}")
	} else {
		address.to_string()
	}
}

pub(crate) async fn case_lookup_in(
	args: &CaseLookupArgs,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let citation = args
		.citation
		.as_deref()
		.map(str::trim)
		.filter(|citation| !citation.is_empty());
	let docket = args
		.docket
		.as_deref()
		.map(str::trim)
		.filter(|docket| !docket.is_empty());
	// The field CourtListener's search reads, and the words asked of it.
	let (field, wanted) = match (citation, docket) {
		(Some(_), Some(_)) => {
			return Err(ToolExecutionError::other(
				"give `citation` or `docket`, not both",
			));
		}
		(Some(citation), None) => ("citation", citation),
		(None, Some(docket)) => ("docketNumber", docket),
		(None, None) => {
			return Err(ToolExecutionError::other(
				"give a citation, such as 347 U.S. 483, or a docket number",
			));
		}
	};
	let wanted = spaced(wanted);
	if wanted.chars().count() > 100 || wanted.contains(['"', '\\']) {
		return Err(ToolExecutionError::other(
			"a citation or a docket number is at most 100 characters, without quotes",
		));
	}
	let shown = limit_of_between(args.limit, MAX_CASES)?;
	let Some(token) = keys
		.get("courtlistener")
		.map(str::trim)
		.filter(|token| !token.is_empty())
	else {
		return Err(ToolExecutionError::other(
			"CourtListener needs a token: set `courtlistener` in [keys] in the configuration. A free \
			 one is at https://www.courtlistener.com/profile/api-token/",
		));
	};
	// Its search syntax reads a field by its name and a phrase in quotes.
	let mut url = Url::parse(&endpoints.courtlistener)
		.map_err(|e| ToolExecutionError::other(format!("invalid address: {e}")))?;
	url.query_pairs_mut()
		.append_pair("q", &format!("{field}:(\"{wanted}\")"))
		.append_pair("type", "o");
	let client = http::builder()?
		.timeout(PATIENCE)
		.build()
		.map_err(|e| ToolExecutionError::other(format!("HTTP client setup failed: {e}")))?;
	// Nothing a source says back is shown with the token in it.
	let hidden = |error: String| ToolExecutionError::other(keys.redact(&error));
	let answer = http::read(
		http::send(
			client
				.get(url.as_str())
				.header("authorization", format!("Token {token}")),
			"application/json",
		)
		.await
		.map_err(|e| hidden(e.to_string()))?,
		http::CAP,
	)
	.await
	.map_err(|e| hidden(e.to_string()))?;
	if answer.status == 401 || answer.status == 403 {
		return Err(hidden(format!(
			"CourtListener answered {}: {}",
			answer.status,
			http::first_words(&answer.body, 120)
		)));
	}
	if !answer.ok() {
		return Err(hidden(http::refused(&answer).to_string()));
	}
	let value = json_of(&answer)?;
	let count = value["count"].as_u64().unwrap_or(0);
	let results: Vec<Value> = value["results"].as_array().cloned().unwrap_or_default();
	let mut out = format!(
		"case_lookup: {wanted} · CourtListener counts {count} · {} shown · asked {} · its case law \
		 search, published opinions\n",
		results.len().min(shown),
		now()
	);
	let mut cited = false;
	for (at, case) in results.iter().take(shown).enumerate() {
		let text = |key: &str| case[key].as_str().unwrap_or("").trim().to_string();
		let citations: Vec<&str> = case["citation"]
			.as_array()
			.into_iter()
			.flatten()
			.filter_map(Value::as_str)
			.collect();
		if field == "citation" && citations.iter().any(|held| spaced(held) == wanted) {
			cited = true;
		}
		let judge = text("judge");
		out.push_str(&format!(
			"{}. {} · {} · decided {}{} · {}{}\n   {}\n",
			at + 1,
			text("caseName"),
			text("court"),
			if text("dateFiled").is_empty() {
				"on no date given".to_string()
			} else {
				text("dateFiled")
			},
			if judge.is_empty() {
				String::new()
			} else {
				format!(" · {judge}")
			},
			text("status"),
			if citations.is_empty() {
				String::new()
			} else {
				format!(" · cited {}", citations.join("; "))
			},
			case_url(&text("absolute_url"))
		));
		let snippet: String = case["opinions"][0]["snippet"]
			.as_str()
			.unwrap_or("")
			.replace("<mark>", "")
			.replace("</mark>", "");
		let snippet = spaced(&snippet);
		if !snippet.is_empty() {
			out.push_str(&format!("   {}\n", cut(&snippet, 280)));
		}
	}
	if field == "citation" && !cited {
		out.push_str(&format!(
			"none of these is cited as {wanted}: they are the nearest the search found, so check \
			 the citation\n"
		));
	}
	if results.is_empty() {
		out.push_str("nothing to show: check the citation or the docket number\n");
	}
	out.push_str("an opinion begins at its address. Later treatment is not looked up here, and nothing in this answer says a case is still good law\n");
	Ok(out)
}

// ---------------------------------------------------------------------------------------
// The sources
// ---------------------------------------------------------------------------------------

pub(crate) struct Endpoints {
	pub usaspending: String,
	pub congress: String,
	pub govinfo: String,
	pub everycrs: String,
	/// The SEC's host, for its list of tickers and for a company's filings.
	pub edgar: String,
	pub courtlistener: String,
}

impl Endpoints {
	pub(crate) fn live() -> Self {
		Self {
			usaspending: "https://api.usaspending.gov/api/v2/search/spending_by_award/"
				.to_string(),
			congress: "https://api.congress.gov/v3/bill".to_string(),
			govinfo: "https://api.govinfo.gov/search".to_string(),
			everycrs: "https://www.everycrsreport.com/reports.csv".to_string(),
			edgar: "https://www.sec.gov".to_string(),
			courtlistener: "https://www.courtlistener.com/api/rest/v4/search/".to_string(),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::http::standin;
	use crate::loop_v1::tools::kept::scratch::Scratch;

	const AWARDS: &str = r#"{"spending_level":"awards","limit":10,"results":[
{"internal_id":309494502,"Award ID":"N0001917C0001","Recipient Name":"LOCKHEED MARTIN CORPORATION","Award Amount":35135514910.2,"Description":"LRIP LOT 12 ADVANCE ACQUISITION CONTRACT","Start Date":"2017-11-17","End Date":"2031-03-31","Awarding Agency":"Department of Defense","Awarding Sub Agency":"Defense Contract Management Agency","NAICS":{"code":"336411","description":"AIRCRAFT MANUFACTURING"},"generated_internal_id":"CONT_AWD_N0001917C0001_9700_-NONE_"},
{"internal_id":368379430,"Award ID":"W912NW26PA034","Recipient Name":"SIKORSKY AIRCRAFT CORPORATION","Award Amount":1762.62,"Description":null,"Start Date":null,"End Date":null,"Awarding Agency":"Department of Defense","Awarding Sub Agency":"Department of the Army","NAICS":null,"generated_internal_id":"CONT_AWD_W912NW26PA034_9700_-NONE_"}
],"page_metadata":{"page":1,"hasNext":true,"last_record_unique_id":368379430}}"#;

	const BILLS: &str = r#"{"bills":[
{"congress":119,"introducedDate":"2025-09-17","latestAction":{"actionDate":"2025-09-17","text":"Referred to the House Committee on Rules."},"number":"730","originChamber":"House","title":"Providing for consideration of the joint resolution (H.J.Res.4)","type":"HRES","updateDate":"2026-12-05","url":"https://api.congress.gov/v3/bill/119/hres/730?format=json"},
{"congress":119,"introducedDate":"2026-03-04","latestAction":{"actionDate":"2026-12-04","text":"Passed House without amendment."},"number":"1234","originChamber":"House","title":"Missile Defense Integration Act of 2026","type":"HR","updateDate":"2026-12-04","url":"https://api.congress.gov/v3/bill/119/hr/1234?format=json"},
{"congress":119,"introducedDate":"2026-01-06","latestAction":{"actionDate":"2026-12-03","text":"Read twice and referred to the Committee on Armed Services."},"number":"45","originChamber":"Senate","title":"A bill to establish a missile defense review, and for other purposes","type":"S","updateDate":"2026-12-03","url":"https://api.congress.gov/v3/bill/119/s/45?format=json"}
],"pagination":{"count":20377,"next":"https://api.congress.gov/v3/bill/119?offset=3"},"request":{"congress":"119","contentType":"application/json","format":"json"}}"#;

	/// What api.data.gov answered the shared demo key on 2026-12-06, a minute after a 429.
	const UNAUTHORIZED: &str = r#"{"error":{"code":"API_KEY_UNAUTHORIZED","message":"The api_key supplied is not authorized to access the given service. Contact us for assistance: https://api.data.gov:443"}}"#;

	const GOVINFO: &str = r#"{"count":3717,"offsetMark":"AoE/abc","results":[
{"title":"Public Law 118-5","packageId":"PLAW-118-5","granuleId":"PLAW-118-5","lastModified":"2024-04-01T00:00:00Z","governmentAuthor":["Congress","House of Representatives"],"dateIssued":"2024-03-23","collectionCode":"PLAW","download":{"pdfLink":"https://api.govinfo.gov/packages/PLAW-118-5/pdf/PLAW-118-5"}},
{"title":"Hearing: Hypersonics","packageId":"CHRG-118hhrg","granuleId":"CHRG-118hhrg","dateIssued":"2024-06-01","collectionCode":"CHRG","download":{}}
]}"#;

	const CRS_TEXT: &str = r#"number,url,sha1,latestPubDate,title,latestPDF,latestHTML
R47639,reports/R47639.json,ab,2026-12-04,"Presidential Medal of Freedom, and other things",files/a.pdf,files/a.html
R48000,reports/R48000.json,cd,2026-11-02,Missile Defense in the Indo-Pacific,files/b.pdf,files/b.html
IF13067,reports/IF13067.json,ef,2026-12-04,Defense Primer: U.S. Southern Command (SOUTHCOM),files/c.pdf,files/c.html
R47500,reports/R47500.json,gh,2025-06-01,China's Missile Defense Debate and Space,files/d.pdf,files/d.html
LSB10336,reports/LSB10336.json,ij,2026-12-03,"The Department's Authority to Expand Expedited Removal",files/e.pdf,files/e.html
"#;

	fn ask(query: &str) -> CrsSearchArgs {
		CrsSearchArgs {
			query: query.to_string(),
			limit: None,
		}
	}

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
			window(Some(2026), "2026-12-05"),
			Ok(("2025-10-01".to_string(), "2026-09-30".to_string()))
		);
		assert_eq!(
			window(Some(2027), "2026-12-05"),
			Ok(("2026-10-01".to_string(), "2026-12-05".to_string()))
		);
		assert_eq!(window(Some(2008), "2026-12-05").unwrap().0, "2007-10-01");
		assert!(window(Some(2007), "2026-12-05").is_err());
		let (start, end) = window(None, "2026-12-05").unwrap();
		assert_eq!(end, "2026-12-05");
		assert!(start < end && start.starts_with("20"), "{start}");
	}

	#[test]
	fn a_day_and_a_congress_are_worked_out_from_the_calendar() {
		assert_eq!(civil(0), "1970-01-01");
		assert_eq!(civil(20_792), "2026-12-05");
		assert_eq!(congress_of("2026-12-05"), Some(119));
		assert_eq!(congress_of("2025-01-03"), Some(119));
		assert_eq!(congress_of("2027-03-01"), Some(120));
		assert_eq!(congress_of("1999-01-01"), Some(106));
		assert_eq!(congress_of("abcd-01-01"), None);
		assert!(day(0).as_str() > "2020-01-01");
		assert!(day(365) < day(0));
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

	#[test]
	fn words_are_small_and_short_ones_do_not_count() {
		assert_eq!(
			words_of("Missile  Defense, HR-2 a"),
			["missile", "defense", "hr"]
		);
		assert!(words_of("!!! a I").is_empty());
	}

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

	const TICKERS: &str = r#"{"0":{"cik_str":320193,"ticker":"AAPL","title":"Apple Inc."},
"1":{"cik_str":789019,"ticker":"MSFT","title":"MICROSOFT CORP"},
"2":{"cik_str":1018963,"ticker":"AMD","title":"ADVANCED MICRO DEVICES INC"},
"3":{"cik_str":1800,"ticker":"ABXB","title":"BANCO ABXB S.A."}}"#;

	const SUBMISSIONS: &str = r#"{"cik":320193,"entityType":"operating","sic":3571,"sicDescription":"Electronic Computers","name":"Apple Inc.","tickers":["AAPL"],"exchanges":["Nasdaq"],"ein":"94-2408112","stateOfIncorporation":"CA","fiscalYearEnd":"0930",
"filings":{"recent":{"accessionNumber":["0000320193-25-000079","0000320193-25-000012","0000320193-24-000106","0000320193-24-000112"],
"filingDate":["2025-10-31","2025-07-31","2024-11-01","2024-10-04"],
"reportDate":["2025-09-27","2025-06-28","2024-09-28",""],
"form":["10-K","10-Q","10-K","8-K"],
"primaryDocument":["aapl-20250927.htm","aapl-20250628.htm","aapl-20240928.htm","aapl-8k_20241004.htm"]},"files":[]}}"#;

	const CONTACT: &str = "Ada Lovelace ada@example.com";

	fn edgar(base: &str) -> Endpoints {
		Endpoints {
			edgar: base.to_string(),
			..Endpoints::live()
		}
	}

	fn filing(company: &str, form: Option<&str>, limit: Option<usize>) -> EdgarFilingArgs {
		EdgarFilingArgs {
			company: company.to_string(),
			form: form.map(str::to_string),
			limit,
		}
	}

	#[tokio::test]
	async fn a_company_s_filings_are_read_as_the_declared_program() {
		let (base, seen) = standin::serve(vec![
			standin::route(
				"/files/company_tickers.json",
				200,
				"application/json",
				TICKERS,
			),
			standin::route(
				"/submissions/CIK0000320193.json",
				200,
				"application/json",
				SUBMISSIONS,
			),
		]);
		let endpoints = edgar(&base);
		let refused =
			edgar_filing_in(&filing("AAPL", None, None), &endpoints, &Keys::default())
				.await
				.expect_err("no contact");
		assert!(
			refused.to_string().contains(
				"set `edgar_contact` in [keys] in the configuration, as \"Name email@example.com\""
			),
			"{refused}"
		);
		let keys = Keys {
			edgar_contact: Some(CONTACT.to_string()),
			..Keys::default()
		};
		let out = edgar_filing_in(&filing(" aapl ", None, None), &endpoints, &keys)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.starts_with(
				"edgar_filing: Apple Inc. · CIK 320193 · Nasdaq · Electronic Computers · \
				 incorporated in CA · fiscal year ends 0930 · asked "
			),
			"{out}"
		);
		assert!(
			out.contains(&format!(
				"every form: 4 in the recent filings (about a year of them), the first 4 shown, \
				 the latest filed first\n1. 10-K · period 2025-09-27 · filed 2025-10-31 · \
				 0000320193-25-000079 · {base}/Archives/edgar/data/320193/000032019325000079/\
				 aapl-20250927.htm\n"
			)),
			"{out}"
		);
		// A form is matched without its hyphen, and an amendment would follow it.
		let out = edgar_filing_in(&filing("AAPL", Some("10k"), Some(1)), &endpoints, &keys)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.contains(
				"10-K with its amendments: 2 in the recent filings (about a year of them), the \
				 first 1 shown"
			) && !out.contains("10-Q")
				&& !out.contains("0000320193-24-000106"),
			"{out}"
		);
		let seen = seen.lock().unwrap();
		assert!(
			seen.iter()
				.any(|line| line.contains(&format!("user-agent: refinery/1 ({CONTACT})"))),
			"{seen:?}"
		);
	}

	#[tokio::test]
	async fn a_company_is_found_by_cik_by_name_or_not_at_all() {
		let (base, seen) = standin::serve(vec![
			standin::route(
				"/files/company_tickers.json",
				200,
				"application/json",
				TICKERS,
			),
			standin::route(
				"/submissions/CIK0000320193.json",
				200,
				"application/json",
				SUBMISSIONS,
			),
		]);
		let endpoints = edgar(&base);
		let keys = Keys {
			edgar_contact: Some(CONTACT.to_string()),
			..Keys::default()
		};
		// A CIK needs no list.
		let out = edgar_filing_in(&filing("0000320193", Some("8-K"), None), &endpoints, &keys)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.contains("8-K with its amendments: 1 in the recent filings")
				&& out.contains("4. 8-K · period none named · filed 2024-10-04")
				|| out.contains(". 8-K · period none named · filed 2024-10-04"),
			"{out}"
		);
		let seen = seen.lock().unwrap().clone();
		assert!(
			!seen.iter().any(|line| line.contains("company_tickers")),
			"a CIK is asked of the filings alone: {seen:?}"
		);
		// A name that begins the words asked, when only one does.
		let many = no_one(&endpoints, &keys, "a").await;
		assert!(
			many.contains(
				"EDGAR's list has more than one company by \"a\": Apple Inc. (320193)"
			) && many.contains("ADVANCED MICRO DEVICES INC (1018963)"),
			"{many}"
		);
		let none = no_one(&endpoints, &keys, "zzzz").await;
		assert!(
			none.contains("EDGAR's list of tickers has no \"zzzz\""),
			"{none}"
		);
	}

	#[tokio::test]
	async fn what_the_sec_refuses_is_said_without_a_key_in_it() {
		let (base, _seen) = standin::serve(vec![standin::route(
			"/files/company_tickers.json",
			403,
			"text/html",
			"Undeclared Automated Tool",
		)]);
		let endpoints = edgar(&base);
		let keys = Keys {
			edgar_contact: Some(format!("{CONTACT}\nsecond line")),
			..Keys::default()
		};
		let said = edgar_filing_in(&filing("AAPL", None, None), &endpoints, &keys)
			.await
			.expect_err("two lines");
		assert!(
			said.to_string()
				.contains("edgar_contact is one line of at most 120 characters"),
			"{said}"
		);
		let keys = Keys {
			edgar_contact: Some(CONTACT.to_string()),
			..Keys::default()
		};
		let said = edgar_filing_in(&filing("AAPL", None, None), &endpoints, &keys)
			.await
			.expect_err("refused");
		let said = said.to_string();
		assert!(
			said.contains("the SEC answered 403: Undeclared Automated Tool")
				&& said.contains("ten requests a second"),
			"{said}"
		);
		let said = edgar_filing_in(&filing("AAPL", None, Some(101)), &endpoints, &keys)
			.await
			.expect_err("too many");
		assert!(
			said.to_string().contains("limit must be 1..=100, not 101"),
			"{said}"
		);
	}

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
			out.starts_with(
				"case_lookup: 24158 · CourtListener counts 2343 · 1 shown · asked "
			),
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

	/// Live, run by hand. Each answers only with its own key: `edgar_contact` for the SEC and
	/// `courtlistener` for CourtListener, read from the configuration of this run.
	#[tokio::test]
	#[ignore = "makes real network requests"]
	async fn live_filing_and_case() {
		let keys = keys();
		let endpoints = Endpoints::live();
		let filings = edgar_filing_in(
			&EdgarFilingArgs {
				company: "LMT".to_string(),
				form: Some("10-K".to_string()),
				limit: Some(3),
			},
			&endpoints,
			&keys,
		)
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- filings\n{filings}");
		let case = case_lookup_in(
			&CaseLookupArgs {
				citation: Some("347 U.S. 483".to_string()),
				docket: None,
				limit: Some(3),
			},
			&endpoints,
			&keys,
		)
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- case\n{case}");
	}

	/// What `edgar_filing` says when no one company is meant.
	async fn no_one(endpoints: &Endpoints, keys: &Keys, company: &str) -> String {
		edgar_filing_in(&filing(company, None, None), endpoints, keys)
			.await
			.expect_err("not one company")
			.to_string()
	}

	/// What `case_lookup` says when it refuses an ask.
	async fn refused(endpoints: &Endpoints, keys: &Keys, args: &CaseLookupArgs) -> String {
		case_lookup_in(args, endpoints, keys)
			.await
			.expect_err("refused")
			.to_string()
	}

	/// Live smoke, run by hand, with no key: `cargo test --locked -- --ignored live_public`
	#[tokio::test]
	#[ignore = "makes real network requests, slowly"]
	async fn live_public_record_without_a_key() {
		let endpoints = Endpoints::live();
		let today = day(0);
		let started = std::time::Instant::now();
		let awards = contract_lookup_in(
			&ContractLookupArgs {
				recipient: Some("Lockheed Martin".to_string()),
				agency: None,
				naics: None,
				year: Some(2026),
				limit: Some(5),
			},
			&endpoints,
			&today,
		)
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- awards, {:?}\n{awards}", started.elapsed());
		let started = std::time::Instant::now();
		let bills = congress_search_in(
			&CongressSearchArgs {
				query: "missile defense".to_string(),
				bill_type: None,
				congress: None,
				limit: Some(5),
			},
			&endpoints,
			&Keys::default(),
			&today,
		)
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- bills, {:?}\n{bills}", started.elapsed());
		let started = std::time::Instant::now();
		let docs = govinfo_search_in(
			&GovinfoSearchArgs {
				query: "hypersonic".to_string(),
				collection: Some("PLAW".to_string()),
				limit: Some(3),
			},
			&endpoints,
			&Keys::default(),
		)
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- documents, {:?}\n{docs}", started.elapsed());
		let started = std::time::Instant::now();
		let reports = crs_search_in(&ask("missile defense"), &endpoints, None)
			.await
			.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- reports, {:?}\n{reports}", started.elapsed());
	}
}
