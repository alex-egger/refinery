//! `sam_lookup`: SAM.gov's public record, with a key and a budget.
//!
//! SAM.gov answers only to a key, and a personal key allows about ten calls a day. So every call
//! is counted in the memory file, at most eight a day; an answer to the same question is served
//! again from the file for a day, and no call is spent; and a refusal says what is left. The
//! three actions give opportunities posted in a window, who is registered under a UEI or a name,
//! and who is excluded from federal work. An exclusion found is a fact; none found is not a
//! clearance.

use std::{sync::Arc, time::Duration};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{dates, http, osint_lookup::under, web};
use crate::loop_v1::{
	dotenv::Keys,
	memory::{NewSource, Origin, Store, Unit},
};

/// The calls a day kept for SAM.gov here. Its personal key allows about ten.
const A_DAY: i64 = 8;
/// How long an answer is served again rather than asked for.
const FRESH_FOR: Duration = Duration::from_secs(86_400);
/// How many records one call asks for, to choose the newest from.
const PAGE: usize = 100;
/// The most records one answer shows.
const MOST: usize = 50;
/// The key's name in the configuration, and the name its count is kept under.
const KEY: &str = "sam_gov";

const NO_KEY: &str = "SAM.gov needs a key: set `sam_gov` in [keys] in the configuration. A free \
                      one is made on the Account Details page of sam.gov, and it allows about \
                      ten calls a day";

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SamLookupArgs {
	/// `opportunity`: federal opportunities posted in a window. `entity`: who is registered, by a
	/// UEI or a name. `exclusion`: who is excluded from federal work, by a UEI or a name.
	pub action: String,
	/// For an opportunity: words of its title. For an entity or an exclusion: a name, or a UEI
	/// of twelve characters.
	pub query: Option<String>,
	/// A NAICS code, two to six digits (opportunities).
	pub naics: Option<String>,
	/// A product or service code, as `J015` (opportunities).
	pub psc: Option<String>,
	/// A state's two letters, as the place of performance (opportunities).
	pub state: Option<String>,
	/// Kinds of notice as `k,o`: `k` combined synopsis and solicitation, `o` solicitation, `p`
	/// presolicitation, `s` special notice, `r` sources sought, `a` award notice, `u` justification
	/// and approval, `g` surplus property, `i` intent to bundle.
	pub notice_type: Option<String>,
	/// For an opportunity: posted in the last N days, 1 to 366. Thirty when omitted.
	pub days: Option<u16>,
	/// How many records to show, 1 to 50. Ten when omitted.
	pub limit: Option<usize>,
}

pub struct SamLookup;

impl Tool for SamLookup {
	const NAME: &'static str = "sam_lookup";
	type Error = ToolExecutionError;
	type Args = SamLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"SAM.gov's public record: federal opportunities posted in a window, by words of the title, a NAICS code, a product or service code, a state and a kind of notice; who is registered, by UEI or by name; and who is excluded from federal work. It needs the `sam_gov` key, whose personal allowance is about ten calls a day, so each answer is kept for a day and served again without a call. No exclusion found is not a clearance."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["action"],"properties":{
			"action":{"type":"string","description":"opportunity, entity or exclusion"},
			"query":{"type":"string","description":"For an opportunity: words of its title. For an entity or an exclusion: a name or a twelve-character UEI"},
			"naics":{"type":"string","description":"A NAICS code of two to six digits (opportunities)"},
			"psc":{"type":"string","description":"A product or service code, as J015 (opportunities)"},
			"state":{"type":"string","description":"A state's two letters, as the place of performance (opportunities)"},
			"notice_type":{"type":"string","description":"Kinds of notice as k,o: k combined synopsis and solicitation, o solicitation, p presolicitation, s special notice, r sources sought, a award notice (opportunities)"},
			"days":{"type":"integer","description":"Posted in the last N days, 1 to 366; 30 when omitted (opportunities)"},
			"limit":{"type":"integer","description":"How many records to show, 1 to 50; 10 when omitted"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		sam_lookup_in(
			&args,
			&Endpoints::live(),
			&crate::loop_v1::keys::keys(),
			crate::loop_v1::memory::open_store(),
			unix_now(),
		)
		.await
	}
}

/// Where SAM.gov is asked. The real one; a test gives its own.
pub(crate) struct Endpoints {
	pub sam: String,
}

impl Endpoints {
	pub(crate) fn live() -> Self {
		Self {
			sam: "https://api.sam.gov".to_string(),
		}
	}
}

fn unix_now() -> i64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|passed| passed.as_secs() as i64)
		.unwrap_or(0)
}

fn other(text: String) -> ToolExecutionError {
	ToolExecutionError::other(text)
}

fn words(value: &Value, key: &str) -> String {
	value[key].as_str().unwrap_or_default().trim().to_string()
}

/// A Unix day as SAM.gov writes one: `12/06/2026`.
fn slash_day(unix: i64) -> String {
	let stamp = dates::stamp(unix);
	format!("{}/{}/{}", &stamp[5..7], &stamp[8..10], &stamp[..4])
}

/// A day as SAM.gov writes it in an exclusion's actions, `03-13-2015`, as `2015-03-13`. A
/// registration's dates come as `2018-07-24` and are left as they are.
fn iso_day(text: &str) -> String {
	let parts: Vec<&str> = text.trim().split('-').collect();
	match parts.as_slice() {
		[month, day, year] if year.len() == 4 && month.len() <= 2 && day.len() <= 2 => {
			format!("{year}-{month}-{day}")
		}
		_ => text.trim().to_string(),
	}
}

/// What a refusal's body says on one line: its message when it is JSON that carries one, and its
/// first words otherwise.
fn said(body: &[u8]) -> String {
	let value: Option<Value> = serde_json::from_slice(body).ok();
	let message = value.as_ref().and_then(|value| {
		["error", "message"]
			.into_iter()
			.find_map(|key| match &value[key] {
				Value::String(text) => Some(text.clone()),
				Value::Object(fields) => fields.get("message")?.as_str().map(str::to_string),
				_ => None,
			})
	});
	message.unwrap_or_else(|| http::first_words(body, 160))
}

/// An amount as SAM.gov sends it, `800620`, as `$800,620`.
fn money(text: &str) -> String {
	let digits: String = text.chars().filter(char::is_ascii_digit).collect();
	if digits.is_empty() {
		return String::new();
	}
	let mut out = String::new();
	for (index, digit) in digits.chars().enumerate() {
		if index > 0 && (digits.len() - index).is_multiple_of(3) {
			out.push(',');
		}
		out.push(digit);
	}
	format!("${out}")
}

/// A UEI is twelve capital letters and digits; anything else is a name.
fn is_uei(text: &str) -> bool {
	text.len() == 12
		&& text
			.bytes()
			.all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

/// What is asked of SAM.gov.
struct Request {
	path: &'static str,
	query: Vec<(&'static str, String)>,
	/// How many records to show.
	limit: usize,
	/// What was asked, for the answer's first line.
	said: String,
	/// The answer's name as it is kept.
	title: String,
}

impl Request {
	/// The address without the key: what an answer is kept under.
	fn address(&self, base: &str) -> String {
		let query = self
			.query
			.iter()
			.map(|(name, value)| format!("{name}={value}"))
			.collect::<Vec<_>>()
			.join("&");
		format!("{base}{}?{query}", self.path)
	}

	/// What SAM.gov says when it has nothing for this: it answers 404 for an empty result.
	fn nothing(&self) -> &'static str {
		match self.path {
			"/opportunities/v2/search" => {
				"SAM.gov has no opportunity posted in that window with those words and codes\n"
			}
			"/entity-information/v3/entities" => {
				"SAM.gov has no registration under that name or UEI · a firm is registered \
				 under its legal name, so a trading name may find nothing\n"
			}
			_ => {
				"SAM.gov has no exclusion record under that name or UEI · a list that holds \
				 none is not a clearance\n"
			}
		}
	}
}

fn request(args: &SamLookupArgs, now: i64) -> Result<Request, ToolExecutionError> {
	let limit = args.limit.unwrap_or(10);
	if !(1..=MOST).contains(&limit) {
		return Err(other(format!("limit is 1..={MOST}, not {limit}")));
	}
	let given = args.action.trim().to_ascii_lowercase();
	let asked = args.query.as_deref().unwrap_or_default().trim().to_string();
	if asked.chars().count() > 120 || asked.chars().any(char::is_control) {
		return Err(other(format!(
			"query is at most 120 characters on one line, not {asked:?}"
		)));
	}
	match given.as_str() {
		"opportunity" | "opportunities" => opportunity(args, &asked, limit, now),
		"entity" | "registration" => named(
			"/entity-information/v3/entities",
			"legalBusinessName",
			&asked,
			"entity",
			"registrations",
			limit,
		),
		"exclusion" | "excluded" => named(
			"/entity-information/v4/exclusions",
			"exclusionName",
			&asked,
			"exclusion",
			"exclusions",
			limit,
		),
		_ => Err(other(format!(
			"action is opportunity, entity or exclusion, not {:?}",
			args.action.trim()
		))),
	}
}

fn opportunity(
	args: &SamLookupArgs,
	title: &str,
	limit: usize,
	now: i64,
) -> Result<Request, ToolExecutionError> {
	let psc = args
		.psc
		.as_deref()
		.unwrap_or_default()
		.trim()
		.to_ascii_uppercase();
	if !psc.is_empty()
		&& (!(1..=4).contains(&psc.len())
			|| !psc
				.bytes()
				.all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit()))
	{
		return Err(other(format!(
			"psc is a code of one to four letters and digits, as J015, not {psc:?}"
		)));
	}
	let state = args
		.state
		.as_deref()
		.unwrap_or_default()
		.trim()
		.to_ascii_uppercase();
	if !state.is_empty()
		&& (state.len() != 2 || !state.bytes().all(|byte| byte.is_ascii_uppercase()))
	{
		return Err(other(format!(
			"state is a state's two letters, as MO, not {state:?}"
		)));
	}
	let naics = args.naics.as_deref().unwrap_or_default().trim().to_string();
	if !naics.is_empty()
		&& (!(2..=6).contains(&naics.len())
			|| !naics.bytes().all(|byte| byte.is_ascii_digit()))
	{
		return Err(other(format!(
			"naics is a code of two to six digits, not {naics:?}"
		)));
	}
	let kinds: Vec<String> = args
		.notice_type
		.as_deref()
		.unwrap_or_default()
		.split(',')
		.map(|kind| kind.trim().to_ascii_lowercase())
		.filter(|kind| !kind.is_empty())
		.collect();
	for kind in &kinds {
		if !matches!(
			kind.as_str(),
			"k" | "o" | "p" | "s" | "r" | "a" | "u" | "g" | "i"
		) {
			return Err(other(format!(
				"notice_type is letters from k, o, p, s, r, a, u, g and i, as k,o, not {kind:?}"
			)));
		}
	}
	let days = args.days.unwrap_or(30);
	if !(1..=366).contains(&days) {
		return Err(other(format!("days is 1..=366, not {days}")));
	}
	if title.is_empty()
		&& naics.is_empty()
		&& psc.is_empty()
		&& state.is_empty()
		&& kinds.is_empty()
	{
		return Err(other(
			"an opportunity search needs a word of the title (query), a naics, a psc, a state \
			 or a notice_type"
				.to_string(),
		));
	}
	let mut query: Vec<(&'static str, String)> = vec![
		("limit", PAGE.to_string()),
		(
			"postedFrom",
			slash_day(now.saturating_sub(i64::from(days) * 86_400)),
		),
		("postedTo", slash_day(now)),
	];
	let mut described: Vec<String> = Vec::new();
	if !title.is_empty() {
		query.push(("title", title.to_string()));
		described.push(format!("whose title holds {title:?}"));
	}
	if !naics.is_empty() {
		query.push(("ncode", naics.clone()));
		described.push(format!("NAICS {naics}"));
	}
	if !psc.is_empty() {
		query.push(("ccode", psc.clone()));
		described.push(format!("PSC {psc}"));
	}
	if !state.is_empty() {
		query.push(("state", state.clone()));
		described.push(format!("performed in {state}"));
	}
	if !kinds.is_empty() {
		query.push(("ptype", kinds.join(",")));
		described.push(format!("notice kind {}", kinds.join(",")));
	}
	Ok(Request {
		path: "/opportunities/v2/search",
		query,
		limit,
		said: format!(
			"opportunities {}, posted in the last {days} days",
			described.join(", ")
		),
		title: format!("SAM.gov opportunities, the last {days} days"),
	})
}

/// A registration or an exclusion, by a UEI or by part of a name.
fn named(
	path: &'static str,
	by_name: &'static str,
	asked: &str,
	what: &str,
	plural: &str,
	limit: usize,
) -> Result<Request, ToolExecutionError> {
	if asked.is_empty() {
		return Err(other(format!(
			"an {what} search needs a UEI or part of a name in query"
		)));
	}
	let upper = asked.to_ascii_uppercase();
	let (asked, by) = if is_uei(&upper) {
		(upper, "ueiSAM")
	} else {
		(asked.to_string(), by_name)
	};
	Ok(Request {
		path,
		query: vec![(by, asked.clone())],
		limit,
		said: format!("{plural} named {asked:?}"),
		title: format!("SAM.gov {plural} named {asked}"),
	})
}

// ---------------------------------------------------------------------------------------
// The answers
// ---------------------------------------------------------------------------------------

/// The key SAM.gov keeps a path's records under.
fn list_of(path: &str) -> &'static str {
	match path {
		"/opportunities/v2/search" => "opportunitiesData",
		"/entity-information/v3/entities" => "entityData",
		_ => "excludedEntity",
	}
}

fn counted(count: u64, one: &str, many: &str) -> String {
	match count {
		1 => format!("1 {one}"),
		_ => format!("{count} {many}"),
	}
}

fn opportunities(found: &Value, limit: usize) -> String {
	let total = found["totalRecords"].as_u64().unwrap_or(0);
	let mut rows: Vec<Value> = found["opportunitiesData"]
		.as_array()
		.cloned()
		.unwrap_or_default();
	rows.sort_by_key(|a| std::cmp::Reverse(words(a, "postedDate")));
	let sent = rows.len();
	let mut out = if u64::try_from(sent).unwrap_or(u64::MAX) >= total {
		format!(
			"{}, newest posted first\n",
			counted(total, "opportunity", "opportunities")
		)
	} else {
		format!(
			"{} answered for; the newest {} of the first {sent} SAM.gov sent\n",
			counted(total, "opportunity", "opportunities"),
			rows.len().min(limit)
		)
	};
	for (index, row) in rows.iter().take(limit).enumerate() {
		let mut parts = vec![
			format!("{}. {}", index + 1, words(row, "title")),
			words(row, "type"),
		];
		let office: Vec<String> = ["department", "subTier", "office"]
			.into_iter()
			.map(|key| words(row, key))
			.filter(|part| !part.is_empty())
			.collect();
		parts.push(office.join(" / "));
		parts.push(format!("posted {}", words(row, "postedDate")));
		if !words(row, "responseDeadLine").is_empty() {
			parts.push(format!("closes {}", words(row, "responseDeadLine")));
		}
		if !words(row, "naicsCode").is_empty() {
			parts.push(format!("NAICS {}", words(row, "naicsCode")));
		}
		if !words(row, "classificationCode").is_empty() {
			parts.push(format!("PSC {}", words(row, "classificationCode")));
		}
		if !words(row, "typeOfSetAsideDescription").is_empty() {
			parts.push(words(row, "typeOfSetAsideDescription"));
		}
		let place = &row["placeOfPerformance"];
		let city = words(&place["city"], "name");
		let state_code = words(&place["state"], "code");
		if !city.is_empty() || !state_code.is_empty() {
			parts.push(format!("performed in {city}, {state_code}"));
		}
		let award = &row["award"];
		if !words(award, "number").is_empty() {
			parts.push(format!(
				"awarded to {} for {} on {}",
				words(&award["awardee"], "name"),
				money(&words(award, "amount")),
				iso_day(&words(award, "date"))
			));
		}
		if words(row, "active") == "No" {
			parts.push(format!("archived {}", words(row, "archiveDate")));
		}
		parts.push(format!(
			"https://sam.gov/opp/{}/view",
			words(row, "noticeId")
		));
		out.push_str(&parts.join(" · "));
		out.push('\n');
	}
	out.push_str(
		"each notice's full text is on its page at sam.gov, to be read there with web_fetch; \
		 SAM.gov's own link to a description needs the key, so it is not given here\n",
	);
	out
}

fn entities(found: &Value, limit: usize) -> String {
	let rows: Vec<Value> = found["entityData"].as_array().cloned().unwrap_or_default();
	let mut out = format!(
		"{} answered, the first {} shown\n",
		counted(rows.len() as u64, "registration", "registrations"),
		rows.len().min(limit)
	);
	for (index, row) in rows.iter().take(limit).enumerate() {
		let registration = &row["entityRegistration"];
		let address = &row["coreData"]["physicalAddress"];
		let trading = words(registration, "dbaName");
		let flagged = if words(registration, "exclusionStatusFlag") == "Y" {
			"an active exclusion is flagged"
		} else {
			"no active exclusion is flagged"
		};
		out.push_str(&format!(
			"{}. {}{} · UEI {} · CAGE {} · {}, registered {}, expires {} · for {} · {}, {} {}, \
			 {} · {}\n",
			index + 1,
			words(registration, "legalBusinessName"),
			if trading.is_empty() {
				String::new()
			} else {
				format!(" (trading as {trading})")
			},
			words(registration, "ueiSAM"),
			words(registration, "cageCode"),
			words(registration, "registrationStatus"),
			iso_day(&words(registration, "registrationDate")),
			iso_day(&words(registration, "registrationExpirationDate")),
			words(registration, "purposeOfRegistrationDesc"),
			words(address, "city"),
			words(address, "stateOrProvinceCode"),
			words(address, "zipCode"),
			words(address, "countryCode"),
			flagged,
		));
	}
	out
}

/// Whether an exclusion record has ended.
fn ended(row: &Value) -> Option<String> {
	row["exclusionActions"]["listOfActions"]
		.as_array()
		.into_iter()
		.flatten()
		.find_map(|action| {
			let when = words(action, "terminationDate");
			(!when.is_empty()).then(|| iso_day(&when))
		})
}

fn exclusions(found: &Value, limit: usize) -> String {
	let rows: Vec<Value> = found["excludedEntity"]
		.as_array()
		.cloned()
		.unwrap_or_default();
	let active = rows.iter().filter(|row| ended(row).is_none()).count();
	let mut out = format!(
		"{} answered, {active} of them with no end recorded\n",
		counted(rows.len() as u64, "exclusion record", "exclusion records")
	);
	for (index, row) in rows.iter().take(limit).enumerate() {
		let details = &row["exclusionDetails"];
		let who = &row["exclusionIdentification"];
		let firm = words(who, "entityName");
		let name = if !firm.is_empty() {
			firm
		} else {
			[
				words(who, "prefix"),
				words(who, "firstName"),
				words(who, "middleName"),
				words(who, "lastName"),
				words(who, "suffix"),
			]
			.into_iter()
			.filter(|part| !part.is_empty())
			.collect::<Vec<_>>()
			.join(" ")
		};
		let from = row["exclusionActions"]["listOfActions"][0]["activateDate"]
			.as_str()
			.unwrap_or_default();
		let address = &row["exclusionPrimaryAddress"];
		out.push_str(&format!(
			"{}. {} · {} · {} · {} · {} · active from {} · {} · {}, {}\n",
			index + 1,
			name,
			words(details, "classificationType"),
			words(details, "exclusionType"),
			words(details, "exclusionProgram"),
			words(details, "excludingAgencyName"),
			iso_day(from),
			ended(row).map_or_else(
				|| "no end recorded".to_string(),
				|when| format!("ended {when}"),
			),
			words(address, "city"),
			words(address, "countryCode"),
		));
	}
	out.push_str(
		"SAM.gov's exclusions are one list of several, and a name found on none of them is not \
		 a clearance\n",
	);
	out
}

fn show(request: &Request, found: &Value) -> String {
	if found[list_of(request.path)]
		.as_array()
		.is_none_or(|rows| rows.is_empty())
	{
		return request.nothing().to_string();
	}
	match request.path {
		"/opportunities/v2/search" => opportunities(found, request.limit),
		"/entity-information/v3/entities" => entities(found, request.limit),
		_ => exclusions(found, request.limit),
	}
}

/// Why SAM.gov would not answer, with what to do about it and no word of the key.
fn refused(answer: &http::Answer, keys: &Keys) -> ToolExecutionError {
	if answer.status == 429 {
		return other(
			"SAM.gov says the key is over its limit for the day: a personal key allows about ten \
			 calls, and the count starts again with the day. An answer asked for again is \
			 served from the file without a call"
				.to_string(),
		);
	}
	if answer.status == 401 || answer.status == 403 {
		return other(format!(
			"SAM.gov would not take the `{KEY}` key (answered {}): {}",
			answer.status,
			keys.redact(&said(&answer.body))
		));
	}
	other(format!(
		"SAM.gov answered {}: {}",
		answer.status,
		keys.redact(&said(&answer.body))
	))
}

pub(crate) async fn sam_lookup_in(
	args: &SamLookupArgs,
	endpoints: &Endpoints,
	keys: &Keys,
	store: Option<Arc<Store>>,
	now: i64,
) -> Result<String, ToolExecutionError> {
	let request = request(args, now)?;
	let Some(key) = keys.get(KEY) else {
		return Err(other(NO_KEY.to_string()));
	};
	let address = request.address(&endpoints.sam);
	let mut out = format!(
		"sam_lookup: {} · SAM.gov · asked {}",
		request.said,
		dates::stamp(now)
	);
	// An answer kept within the day is served again, and no call is spent.
	if let Some(store) = &store
		&& let Ok(Some(kept)) = store.latest(&address, FRESH_FOR).await
	{
		out.push_str(&format!(
			" · kept from an answer of {}, no call spent\n",
			kept.source.fetched_at.get(..10).unwrap_or_default()
		));
		out.push_str(&kept.whole());
		out.push_str(&format!(
			"\nSAM.gov's public API: the day's count here is {} of {A_DAY} calls",
			store.spent(KEY).await.unwrap_or(0)
		));
		return Ok(out);
	}
	let spent = match &store {
		Some(store) => store.spent(KEY).await.unwrap_or(0),
		None => 0,
	};
	if spent >= A_DAY {
		return Err(other(format!(
			"SAM.gov: all {A_DAY} of the calls kept for a day have been spent. A personal key \
			 allows about ten, and this one's count starts again with the day; an answer asked \
			 for within the day is served from the file without a call"
		)));
	}
	let mut url = under(&endpoints.sam, request.path)?;
	url.query_pairs_mut()
		.extend_pairs(
			request
				.query
				.iter()
				.map(|(name, value)| (*name, value.as_str())),
		)
		.append_pair("api_key", key);
	let answer = http::get(&url, "application/json", &[]).await;
	// The call was made, so it is counted whatever came back.
	if let Some(store) = &store {
		let _ = store.spend(KEY, 1).await;
	}
	let answer = match answer {
		// An empty result is a 404 at SAM.gov, and a finding rather than a refusal.
		Ok(answer) if answer.ok() || answer.status == 404 => answer,
		Ok(answer) => return Err(refused(&answer, keys)),
		Err(error) => return Err(other(keys.redact(&error.to_string()))),
	};
	let text = if answer.status == 404 {
		request.nothing().to_string()
	} else {
		match http::json(&answer) {
			Ok(found) => show(&request, &found),
			Err(error) => return Err(other(keys.redact(&error.to_string()))),
		}
	};
	// Nothing found is kept like any other answer, so that the same question costs no second
	// call within the day.
	let mut kept = None;
	if let Some(store) = &store {
		let source = NewSource {
			url: &address,
			final_url: &address,
			origin: Origin::Api,
			published_at: "",
			path: "",
			title: &request.title,
			content_type: "text/plain",
			sha256: web::hex(text.as_bytes()),
			status: answer.status,
			bytes: text.len() as u64,
			units: vec![Unit {
				label: "answer".to_string(),
				text: text.clone(),
			}],
		};
		kept = store.put(&source).await.ok();
	}
	Ok(kept_or_not(out, text, kept, spent + 1, store.is_some()))
}

/// The answer with what it says about the call: which it was, and where it is kept.
fn kept_or_not(
	mut out: String,
	text: String,
	kept: Option<i64>,
	spent: i64,
	file: bool,
) -> String {
	if file {
		out.push_str(&format!(
			"\n{text}SAM.gov's public API, with the `{KEY}` key: call {spent} of the {A_DAY} \
			 kept for a day here, as the key allows about ten"
		));
		if let Some(id) = kept {
			out.push_str(&format!(
				". This answer is kept as [S{id}]: asked for again within a day, it is served \
				 from the file and no call is spent"
			));
		}
	} else {
		out.push_str(&format!(
			"\n{text}SAM.gov's public API, with the `{KEY}` key: no memory file is open, so \
			 this call was not counted and the answer was not kept. The key allows about ten \
			 calls a day"
		));
	}
	out
}

#[cfg(test)]
#[allow(
	clippy::await_holding_lock,
	reason = "every test takes its turn with the one installed file"
)]
mod tests {
	use super::*;
	use crate::loop_v1::{
		memory::{TAKEN, install_for_tests, reset_for_tests},
		tools::http::standin,
	};

	/// 2026-12-06T02:03:00Z.
	const NOW: i64 = 1_796_522_580;
	const STAMP: &str = "2026-12-06T02:03:00Z";
	const FAKE: &str = "FAKESAMKEY0123456789";

	/// Every test takes its turn: a sibling reading the file another test installed would do so
	/// on that test's pool.
	fn turn() -> std::sync::MutexGuard<'static, ()> {
		TAKEN.lock().unwrap_or_else(|error| error.into_inner())
	}

	/// A store on a file of its own, and the pool it is on, so that a test can change a row.
	async fn opened() -> (Option<Arc<Store>>, sqlx::SqlitePool) {
		let pool = sqlx::sqlite::SqlitePoolOptions::new()
			.max_connections(1)
			.connect("sqlite::memory:")
			.await
			.unwrap();
		sqlx::migrate!().run(&pool).await.unwrap();
		let store = Arc::new(Store::on(pool.clone(), "/work/app"));
		install_for_tests(Arc::clone(&store));
		(Some(store), pool)
	}

	fn keyed() -> Keys {
		Keys {
			sam_gov: Some(FAKE.to_string()),
			..Keys::default()
		}
	}

	fn at(base: &str) -> Endpoints {
		Endpoints {
			sam: base.to_string(),
		}
	}

	fn asked(seen: &standin::Seen) -> Vec<String> {
		seen.lock()
			.unwrap_or_else(|error| error.into_inner())
			.clone()
	}

	fn opportunities(query: Option<&str>, naics: Option<&str>) -> SamLookupArgs {
		SamLookupArgs {
			action: "opportunity".to_string(),
			query: query.map(str::to_string),
			naics: naics.map(str::to_string),
			..Default::default()
		}
	}

	const OPPORTUNITIES: &str = r#"{"totalRecords":2,"limit":100,"offset":0,"opportunitiesData":[
{"noticeId":"aaaa1111bbbb2222cccc3333dddd4444","title":"RADAR REPAIR KIT  ","solicitationNumber":" W15QKN-26-R-0001 ","department":"DEFENSE LOGISTICS AGENCY","subTier":"DLA AVIATION","office":"DLA AVIATION PHILADELPHIA","postedDate":"2026-11-20","type":"Combined Synopsis/Solicitation","baseType":"Combined Synopsis/Solicitation","archiveType":"aut","archiveDate":"2026-12-20","typeOfSetAsideDescription":null,"responseDeadLine":"2026-12-18 17:00","naicsCode":"334511","classificationCode":"J015","active":"Yes","placeOfPerformance":{"city":{"code":"PHILADELPHIA","name":"Philadelphia"},"state":{"code":"PA","name":"Pennsylvania"},"country":{"code":"USA","name":"United States"}},"linkToAdditionalInfo":null},
{"noticeId":"ffff5555eeee4444dddd3333cccc2222","title":"AWARD NOTICE RADAR","solicitationNumber":"W15QKN-26-P-0002","department":"DEPT OF THE ARMY","subTier":"U.S. ARMY CONTRACTING COMMAND","office":"CCA ROCK ISLAND","postedDate":"2026-12-01","type":"Award Notice","baseType":"Award Notice","typeOfSetAsideDescription":"Total Small Business Set-Aside","responseDeadLine":null,"naicsCode":"334511","classificationCode":"R499","active":"Yes","award":{"date":"2026-11-30","number":"W523TC26C0001","amount":"800620","awardee":{"name":"TEST RANGE LLC","location":{"city":{"code":"KC","name":"Kansas City"},"state":{"code":"MO","name":"Missouri"},"country":{"code":"USA","name":"United States"}}}}}
]}"#;

	const ENTITIES: &str = r#"{"entityData":[{"entityRegistration":{"ueiSAM":"ZQGGHJH74DW7","cageCode":"855J5","legalBusinessName":"INTERNATIONAL BUSINESS MACHINES CORPORATION","dbaName":null,"purposeOfRegistrationDesc":"All Awards","registrationStatus":"Active","registrationDate":"2018-07-24","registrationExpirationDate":"2027-08-10","exclusionStatusFlag":"N"},"coreData":{"physicalAddress":{"addressLine1":"1 New Orchard Road","city":"Armonk","stateOrProvinceCode":"NY","zipCode":"10504","countryCode":"USA"}}}]}"#;

	const EXCLUSIONS: &str = r#"{"totalRecords":2,"excludedEntity":[
{"exclusionDetails":{"classificationType":"Firm","exclusionType":"Ineligible (Proceedings Pending)","exclusionProgram":"Reciprocal","excludingAgencyCode":"DLA","excludingAgencyName":"DEFENSE LOGISTICS AGENCY"},"exclusionIdentification":{"ueiSAM":"KQKWLLDBMDL5","cageCode":null,"entityName":"TEST FUELS GMBH"},"exclusionActions":{"listOfActions":[{"activateDate":"03-13-2015","terminationDate":null,"terminationType":"Indefinite","recordStatus":"Active"}]},"exclusionPrimaryAddress":{"city":"Frankfurt am Main","countryCode":"DEU"}},
{"exclusionDetails":{"classificationType":"Individual","exclusionType":"Voluntary Exclusion","exclusionProgram":"Procurement","excludingAgencyCode":"NAVY","excludingAgencyName":"DEPARTMENT OF THE NAVY"},"exclusionIdentification":{"ueiSAM":null,"prefix":"Ms.","firstName":"A","middleName":null,"lastName":"PERSON"},"exclusionActions":{"listOfActions":[{"activateDate":"01-05-2020","terminationDate":"01-05-2023","terminationType":"Fixed Term","recordStatus":"Inactive"}]},"exclusionPrimaryAddress":{"city":"Naples","countryCode":"ITA"}}]}"#;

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
		assert!(
			again.contains(&format!(
				"asked {} · kept from an answer of 2026-12-06, no call spent\n2 opportunities",
				dates::stamp(NOW + 60)
			)) && again.ends_with("the day's count here is 1 of 8 calls"),
			"{again}"
		);
		assert_eq!(asked(&seen).len(), 1);
		reset_for_tests();
	}

	#[tokio::test]
	async fn a_registration_and_an_exclusion_are_read_by_a_uei_or_by_a_name() {
		let _turn = turn();
		let (base, seen) = standin::serve(vec![
			standin::route(
				"/entity-information/v3/entities",
				200,
				"application/json",
				ENTITIES,
			),
			standin::route(
				"/entity-information/v4/exclusions",
				200,
				"application/json",
				EXCLUSIONS,
			),
		]);
		let (store, pool) = opened().await;
		let by_uei = SamLookupArgs {
			action: "entity".to_string(),
			query: Some("zqgghjh74dw7".to_string()),
			..Default::default()
		};
		let out = sam_lookup_in(&by_uei, &at(&base), &keyed(), store.clone(), NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert_eq!(
			lines[0],
			format!(
				"sam_lookup: registrations named \"ZQGGHJH74DW7\" · SAM.gov · asked {STAMP}"
			)
		);
		assert_eq!(lines[1], "1 registration answered, the first 1 shown");
		assert_eq!(
			lines[2],
			"1. INTERNATIONAL BUSINESS MACHINES CORPORATION · UEI ZQGGHJH74DW7 · CAGE 855J5 · \
			 Active, registered 2018-07-24, expires 2027-08-10 · for All Awards · Armonk, NY \
			 10504, USA · no active exclusion is flagged"
		);
		let by_name = SamLookupArgs {
			action: "exclusion".to_string(),
			query: Some("test fuels".to_string()),
			..Default::default()
		};
		let out = sam_lookup_in(&by_name, &at(&base), &keyed(), store.clone(), NOW)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		let lines: Vec<&str> = out.lines().collect();
		assert_eq!(
			lines[0],
			format!("sam_lookup: exclusions named \"test fuels\" · SAM.gov · asked {STAMP}")
		);
		assert_eq!(
			lines[1],
			"2 exclusion records answered, 1 of them with no end recorded"
		);
		assert_eq!(
			lines[2],
			"1. TEST FUELS GMBH · Firm · Ineligible (Proceedings Pending) · Reciprocal · DEFENSE \
			 LOGISTICS AGENCY · active from 2015-03-13 · no end recorded · Frankfurt am Main, DEU"
		);
		assert_eq!(
			lines[3],
			"2. Ms. A PERSON · Individual · Voluntary Exclusion · Procurement · DEPARTMENT OF THE \
			 NAVY · active from 2020-01-05 · ended 2023-01-05 · Naples, ITA"
		);
		assert_eq!(
			lines[4],
			"SAM.gov's exclusions are one list of several, and a name found on none of them is \
			 not a clearance"
		);
		let requests = asked(&seen);
		assert!(
			requests[0].starts_with(
				"GET /entity-information/v3/entities?ueiSAM=ZQGGHJH74DW7&api_key=FAKESAMKEY0123456789 \
				 HTTP/1.1 | "
			) && requests[1].starts_with(
				"GET \
				 /entity-information/v4/exclusions?exclusionName=test+fuels&api_key=FAKESAMKEY0123456789 \
				 HTTP/1.1 | "
			),
			"{requests:?}"
		);
		// Within the day it is answered from the file.
		let again = sam_lookup_in(&by_name, &at(&base), &keyed(), store.clone(), NOW + 3_600)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			again.contains("no call spent")
				&& again.contains("2 exclusion records answered, 1 of them"),
			"{again}"
		);
		assert_eq!(asked(&seen).len(), 2);
		// A copy older than a day is not served: the kept one is backdated, and it is asked again.
		sqlx::query("UPDATE sources SET fetched_at = '2020-01-01T00:00:00Z'")
			.execute(&pool)
			.await
			.unwrap();
		let again = sam_lookup_in(&by_name, &at(&base), &keyed(), store, NOW + 90_000)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			// Two calls were made before this one.
			again.contains("call 3 of the 8 kept for a day here")
				&& !again.contains("no call spent"),
			"{again}"
		);
		assert_eq!(asked(&seen).len(), 3);
		reset_for_tests();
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
}
