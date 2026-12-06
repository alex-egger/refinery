//! `sam_lookup`: SAM.gov's public record, with a key and a budget.
//!
//! SAM.gov answers only to a key, and a personal key allows about ten calls a day. So every call
//! is counted in the memory file, at most eight a day; an answer to the same question is served
//! again from the file for a day, and no call is spent; and a refusal says what is left. The
//! three actions give opportunities posted in a window, who is registered under a UEI or a name,
//! and who is excluded from federal work. An exclusion found is a fact; none found is not a
//! clearance.
//!
//! Submodules: [`opportunities`], [`registrations`] and [`exclusions`], one action each.

mod exclusions;
mod opportunities;
mod registrations;

use exclusions::exclusions;
use opportunities::{opportunities, opportunity};
use registrations::{entities, named};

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
mod tests;
