//! `country_profile`: a country's public indicators from the World Bank.
//!
//! Each indicator is asked for in its own request, and the answer shows six years with the year
//! each value was measured. An indicator that has stopped is shown as stopped, never as zero. A
//! country is found by its name as the World Bank writes it, by a name it does not, or by either
//! of its codes.

use std::{
	collections::HashMap,
	sync::Arc,
	time::{Duration, SystemTime, UNIX_EPOCH},
};

use futures::future;
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{dates, http, osint_lookup::under};
use crate::loop_v1::memory::now;

/// How many years one profile shows.
const YEARS: u16 = 6;
/// The most indicators one profile asks for.
const MAX_INDICATORS: usize = 20;
/// How long the list of countries is held for, in this process.
const FRESH: Duration = Duration::from_secs(86_400);
/// The first year the World Bank has anything for.
const FIRST_YEAR: u16 = 1960;

/// The indicators asked for when none are named: people, output, prices, work, trade and the
/// military.
const DEFAULT: [&str; 10] = [
	"SP.POP.TOTL",
	"NY.GDP.MKTP.CD",
	"NY.GDP.PCAP.CD",
	"NY.GDP.MKTP.PP.CD",
	"NY.GDP.MKTP.KD.ZG",
	"FP.CPI.TOTL.ZG",
	"SL.UEM.TOTL.ZS",
	"NE.TRD.GNFS.ZS",
	"MS.MIL.XPND.CD",
	"MS.MIL.XPND.GD.ZS",
];

/// Names a country is asked by that the World Bank does not list it under, as they are after
/// [`fold`].
const ALIASES: &[(&str, &str)] = &[
	("america", "USA"),
	("uk", "GBR"),
	("united kingdom", "GBR"),
	("britain", "GBR"),
	("great britain", "GBR"),
	("holland", "NLD"),
	("russia", "RUS"),
	("south korea", "KOR"),
	("korea", "KOR"),
	("rok", "KOR"),
	("north korea", "PRK"),
	("dprk", "PRK"),
	("prc", "CHN"),
	("vietnam", "VNM"),
	("iran", "IRN"),
	("egypt", "EGY"),
	("turkey", "TUR"),
	("czech republic", "CZE"),
	("czechia", "CZE"),
	("czech", "CZE"),
	("slovakia", "SVK"),
	("united arab emirates", "ARE"),
	("uae", "ARE"),
	("ivory coast", "CIV"),
	("laos", "LAO"),
	("syria", "SYR"),
	("moldova", "MDA"),
	("venezuela", "VEN"),
	("bolivia", "BOL"),
	("tanzania", "TZA"),
	("kyrgyzstan", "KGZ"),
	("democratic republic of the congo", "COD"),
	("dr congo", "COD"),
	("drc", "COD"),
	("zaire", "COD"),
	("republic of the congo", "COG"),
	("yemen", "YEM"),
	("hong kong", "HKG"),
	("macau", "MAC"),
	("macao", "MAC"),
	("burma", "MMR"),
	("swaziland", "SWZ"),
	("cape verde", "CPV"),
	("bahamas", "BHS"),
	("gambia", "GMB"),
	("macedonia", "MKD"),
	("east timor", "TLS"),
	("palestine", "PSE"),
	("micronesia", "FSM"),
];

#[derive(Debug, Clone, Deserialize)]
pub struct CountryProfileArgs {
	/// A country's name, or its three- or two-letter code, such as `VNM` or `VN`.
	pub country: String,
	/// World Bank indicator codes, such as `NY.GDP.MKTP.CD`. A default set when omitted.
	#[serde(default)]
	pub indicators: Option<Vec<String>>,
	/// The last year wanted. This year when omitted.
	#[serde(default)]
	pub year: Option<u16>,
}

pub struct CountryProfile;

impl Tool for CountryProfile {
	const NAME: &'static str = "country_profile";
	type Error = ToolExecutionError;
	type Args = CountryProfileArgs;
	type Output = String;

	fn description(&self) -> String {
		"A country's public indicators from the World Bank, six years of each with the year every value was measured: population, GDP, prices, trade and military expenditure, or the indicators named by their codes. A country is found by its name or by its three-letter code."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["country"],"properties":{
			"country":{"type":"string","description":"A country's name, or its three-letter code such as VNM"},
			"indicators":{"type":"array","items":{"type":"string"},"description":"World Bank indicator codes, such as NY.GDP.MKTP.CD; a default set when omitted"},
			"year":{"type":"integer","description":"The last year wanted; this year when omitted"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		country_profile_in(&args, &Endpoints::live()).await
	}
}

/// Where the source is asked. The real one; a test gives its own.
pub(crate) struct Endpoints {
	pub api: String,
}

impl Endpoints {
	pub(crate) fn live() -> Self {
		Self {
			api: "https://api.worldbank.org/v2".to_string(),
		}
	}
}

// ---------------------------------------------------------------------------------------
// The countries
// ---------------------------------------------------------------------------------------

/// A country as the World Bank lists it. A region or an income group is listed the same way,
/// with nothing for its own region.
#[derive(Debug, Clone, Default, Deserialize)]
struct Country {
	id: String,
	#[serde(default, rename = "iso2Code")]
	iso2: String,
	#[serde(default)]
	name: String,
	#[serde(default)]
	region: Part,
	#[serde(default, rename = "incomeLevel")]
	income: Part,
}

/// What a country is part of, by its name.
#[derive(Debug, Clone, Default, Deserialize)]
struct Part {
	#[serde(default)]
	value: String,
}

type List = Vec<Country>;

/// The address of one ask.
fn ask(base: &str, path: &str, pairs: &[(&str, &str)]) -> Result<Url, ToolExecutionError> {
	let mut url = under(base, path)?;
	url.query_pairs_mut().extend_pairs(pairs.iter().copied());
	Ok(url)
}

/// Every country the World Bank lists, read once a day.
async fn list(endpoints: &Endpoints) -> Result<Arc<List>, ToolExecutionError> {
	let url = ask(
		&endpoints.api,
		"/country",
		&[("format", "json"), ("per_page", "400")],
	)?;
	let body = http::daily(&url, "application/json", http::CAP, FRESH).await?;
	parse_list(&body)
}

fn parse_list(body: &[u8]) -> Result<Arc<List>, ToolExecutionError> {
	let value: Value = serde_json::from_slice(body).map_err(|_| {
		ToolExecutionError::other(
			"the World Bank's list of countries is not the JSON it was asked for",
		)
	})?;
	let rows = value
		.as_array()
		.and_then(|answer| answer.get(1))
		.and_then(Value::as_array)
		.ok_or_else(|| {
			ToolExecutionError::other("the World Bank's answer held no list of countries")
		})?;
	let list: List = rows
		.iter()
		.filter_map(|row| serde_json::from_value(row.clone()).ok())
		.collect();
	if list.is_empty() {
		return Err(ToolExecutionError::other(
			"the World Bank's answer held no list of countries",
		));
	}
	Ok(Arc::new(list))
}

/// A name without what keeps two spellings apart: lower case, no accents, letters and spaces.
fn fold(name: &str) -> String {
	let mut kept = String::with_capacity(name.len());
	for ch in name.chars() {
		let plain = match ch {
			'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ă' | 'ą' => Some('a'),
			'è' | 'é' | 'ê' | 'ë' | 'ę' | 'ě' => Some('e'),
			'ì' | 'í' | 'î' | 'ï' | 'ı' => Some('i'),
			'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => Some('o'),
			'ù' | 'ú' | 'û' | 'ü' => Some('u'),
			'ç' | 'ć' | 'č' => Some('c'),
			'ñ' | 'ń' => Some('n'),
			'ž' | 'ź' | 'ż' => Some('z'),
			'š' | 'ś' | 'ş' => Some('s'),
			'đ' | 'ð' => Some('d'),
			'ł' | 'ĺ' | 'ľ' => Some('l'),
			'ř' | 'ŕ' => Some('r'),
			'ğ' | 'ģ' => Some('g'),
			'ß' => {
				kept.push_str("ss");
				None
			}
			'æ' => {
				kept.push_str("ae");
				None
			}
			'œ' => {
				kept.push_str("oe");
				None
			}
			// A hyphen is a word's end; a point, a comma and an apostrophe are nothing.
			'-' => Some(' '),
			'.' | ',' | '\'' => None,
			ch if ch.is_ascii_alphabetic() => Some(ch.to_ascii_lowercase()),
			ch if ch.is_whitespace() => Some(' '),
			_ => None,
		};
		if let Some(plain) = plain {
			kept.push(plain);
		}
	}
	kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether every word of `wanted` is a word of `name`, both as [`fold`] leaves them.
fn holds_every(name: &str, wanted: &str) -> bool {
	let words: Vec<&str> = wanted
		.split(' ')
		.filter(|word| word.chars().count() >= 2)
		.collect();
	!words.is_empty()
		&& words
			.iter()
			.all(|word| name.split(' ').any(|held| held == *word))
}

/// The country asked for, by code, by its name, by a name the World Bank does not use, or as the
/// one country whose name holds every word asked.
fn resolve(list: &List, wanted: &str) -> Result<Country, ToolExecutionError> {
	let wanted = wanted.trim();
	let upper = wanted.to_ascii_uppercase();
	let by_code = list.iter().find(|country| {
		(wanted.chars().count() == 3 && country.id == upper)
			|| (wanted.chars().count() == 2 && country.iso2 == upper)
	});
	let folded = fold(wanted);
	let found = by_code
		.or_else(|| list.iter().find(|country| fold(&country.name) == folded))
		.or_else(|| {
			ALIASES
				.iter()
				.find(|(name, _)| *name == folded)
				.and_then(|(_, id)| list.iter().find(|country| country.id == *id))
		})
		.or_else(|| {
			let near: Vec<&Country> = list
				.iter()
				.filter(|country| holds_every(&fold(&country.name), &folded))
				.collect();
			(near.len() == 1).then(|| near[0])
		});
	found.cloned().ok_or_else(|| {
		// The names that begin with a word asked, so that the next ask can be one of them.
		let near: Vec<String> = list
			.iter()
			.filter(|country| {
				folded.split(' ').any(|word| {
					word.chars().count() >= 2
						&& fold(&country.name)
							.split(' ')
							.any(|held| held.starts_with(word))
				})
			})
			.take(8)
			.map(|country| format!("{} ({})", country.name, country.id))
			.collect();
		ToolExecutionError::other(if near.is_empty() {
			format!(
				"the World Bank lists no country by {wanted:?}: ask by its name or its three-letter code"
			)
		} else {
			format!(
				"the World Bank lists no one country by {wanted:?}; its names that come nearest are {}",
				near.join(", ")
			)
		})
	})
}

// ---------------------------------------------------------------------------------------
// The indicators
// ---------------------------------------------------------------------------------------

/// What one indicator answered.
struct Read {
	/// Its code, as it was asked for.
	code: String,
	/// Its name as the World Bank gives it. `None` when it knows no such indicator.
	name: Option<String>,
	/// When the World Bank last updated the series, as it says.
	updated: String,
	/// Each year asked for, with its value. A year with none has none.
	years: Vec<(u16, Option<f64>)>,
}

/// A number as the answer gives it: `Some(None)` for a year with no value.
fn number(value: &Value) -> Option<Option<f64>> {
	match value {
		Value::Null => Some(None),
		Value::Number(number) => number.as_f64().filter(|value| value.is_finite()).map(Some),
		_ => None,
	}
}

/// One indicator of one country, for the years asked.
async fn read(
	endpoints: &Endpoints,
	id: &str,
	code: &str,
	from: u16,
	to: u16,
) -> Result<Read, ToolExecutionError> {
	let url = ask(
		&endpoints.api,
		&format!("/country/{id}/indicator/{code}"),
		&[
			("format", "json"),
			("date", &format!("{from}:{to}")),
			("per_page", "100"),
		],
	)?;
	let answer = http::get(&url, "application/json", &[]).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	let value: Value = serde_json::from_slice(&answer.body).map_err(|_| {
		ToolExecutionError::other("the World Bank did not answer JSON as it was asked")
	})?;
	// Each year asked for, with nothing in it until the answer gives a value.
	let blank = || (from..=to).map(|year| (year, None)).collect();
	let Some(answer) = value.as_array() else {
		return Err(ToolExecutionError::other(
			"the World Bank's answer was not a list",
		));
	};
	if answer.len() < 2 {
		// Its word for an indicator it does not know, said with a success status.
		return Ok(Read {
			code: code.to_string(),
			name: None,
			updated: String::new(),
			years: blank(),
		});
	}
	let name = answer[1]
		.as_array()
		.and_then(|rows| rows.first())
		.and_then(|row| row["indicator"]["value"].as_str())
		.unwrap_or(code)
		.to_string();
	let updated = answer[0]["lastupdated"].as_str().unwrap_or("").to_string();
	let mut values: HashMap<u16, Option<f64>> = HashMap::new();
	for row in answer[1].as_array().into_iter().flatten() {
		if let (Some(year), Some(value)) = (
			row["date"]
				.as_str()
				.and_then(|date| date.parse::<u16>().ok()),
			number(&row["value"]),
		) {
			values.insert(year, value);
		}
	}
	let years = (from..=to)
		.map(|year| {
			// A year the answer does not name has no value.
			(year, values.get(&year).copied().flatten())
		})
		.collect();
	Ok(Read {
		code: code.to_string(),
		name: Some(name),
		updated,
		years,
	})
}

/// The indicators to ask for, as codes, each once, in the order asked. The default set when none
/// are named.
fn indicators(asked: &Option<Vec<String>>) -> Result<Vec<String>, ToolExecutionError> {
	let Some(codes) = asked.as_ref().filter(|codes| !codes.is_empty()) else {
		return Ok(DEFAULT.iter().map(|code| code.to_string()).collect());
	};
	if codes.len() > MAX_INDICATORS {
		return Err(ToolExecutionError::other(format!(
			"ask for at most {MAX_INDICATORS} indicators at a time, not {}",
			codes.len()
		)));
	}
	let mut once: Vec<String> = Vec::new();
	for code in codes {
		let code = code.trim().to_ascii_uppercase();
		if !(3..=32).contains(&code.len())
			|| !code
				.chars()
				.all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '.')
		{
			return Err(ToolExecutionError::other(format!(
				"an indicator is a World Bank code, such as NY.GDP.MKTP.CD, not {:?}",
				code
			)));
		}
		if !once.contains(&code) {
			once.push(code);
		}
	}
	Ok(once)
}

/// This year, from the clock.
fn this_year() -> u16 {
	let secs = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|passed| passed.as_secs())
		.unwrap_or(0);
	dates::stamp(secs as i64)
		.get(..4)
		.and_then(|year| year.parse().ok())
		.unwrap_or(FIRST_YEAR)
}

/// With a comma every three digits before the point.
fn grouped(value: f64, digits: usize) -> String {
	let text = format!("{value:.digits$}");
	let (whole, rest) = text
		.split_once('.')
		.map_or((text.as_str(), None), |(whole, rest)| (whole, Some(rest)));
	let (sign, digits) = whole
		.strip_prefix('-')
		.map_or(("", whole), |digits| ("-", digits));
	let mut grouped = String::new();
	for (at, ch) in digits.chars().enumerate() {
		if at > 0 && (digits.len() - at).is_multiple_of(3) {
			grouped.push(',');
		}
		grouped.push(ch);
	}
	match rest {
		Some(rest) => format!("{sign}{grouped}.{rest}"),
		None => format!("{sign}{grouped}"),
	}
}

/// A value as the table shows it: a percent with one decimal, a large number in millions or
/// billions, the rest as it is.
fn scaled(value: f64, name: &str) -> String {
	if name.contains('%') {
		return format!("{value:.1}");
	}
	let size = value.abs();
	if size >= 1e12 {
		format!("{:.2} T", value / 1e12)
	} else if size >= 1e9 {
		format!("{:.1} B", value / 1e9)
	} else if size >= 1e6 {
		format!("{:.1} M", value / 1e6)
	} else if size >= 1e3 {
		grouped(value, 1)
	} else {
		format!("{value:.1}")
	}
}

// ---------------------------------------------------------------------------------------
// The answer
// ---------------------------------------------------------------------------------------

pub(crate) async fn country_profile_in(
	args: &CountryProfileArgs,
	endpoints: &Endpoints,
) -> Result<String, ToolExecutionError> {
	let countries = list(endpoints).await?;
	let country = resolve(&countries, &args.country)?;
	let year = args.year.unwrap_or_else(this_year);
	if !(FIRST_YEAR..=this_year()).contains(&year) {
		return Err(ToolExecutionError::other(format!(
			"year must be {FIRST_YEAR}..={}, not {year}",
			this_year()
		)));
	}
	let from = year.saturating_sub(YEARS - 1);
	let codes = indicators(&args.indicators)?;
	let read = future::join_all(
		codes
			.iter()
			.map(|code| read(endpoints, &country.id, code, from, year)),
	)
	.await;
	let (mut rows, mut unknown, mut failed) = (Vec::new(), Vec::new(), Vec::new());
	for (code, answer) in codes.iter().zip(read) {
		match answer {
			Ok(read) if read.name.is_some() => rows.push(read),
			Ok(_) => unknown.push(code.clone()),
			Err(error) => failed.push(format!("{code}: {error}")),
		}
	}
	if rows.is_empty() {
		// Nothing can be shown, so everything that went wrong is said.
		let mut said = Vec::new();
		if !unknown.is_empty() {
			said.push(format!(
				"the World Bank knows no indicator named {}",
				unknown
					.iter()
					.map(|code| format!("`{code}`"))
					.collect::<Vec<_>>()
					.join(", ")
			));
		}
		if !failed.is_empty() {
			said.push(format!(
				"it answered nothing for {} ({}): {}",
				country.name,
				country.id,
				failed.join("; ")
			));
		}
		return Err(ToolExecutionError::other(said.join("; and ")));
	}

	let mut out = format!(
		"country_profile: {} · {} · {} · {} · asked {} · World Bank\n",
		country.name,
		country.id,
		if country.region.value.is_empty() {
			"an aggregate"
		} else {
			country.region.value.as_str()
		},
		if country.income.value.is_empty() {
			"no income group"
		} else {
			country.income.value.as_str()
		},
		now()
	);
	out.push_str(&format!(
		"{from}–{year}, each value in the year it was measured\n"
	));
	out.push_str("| indicator |");
	for year in from..=year {
		out.push_str(&format!(" {year} |"));
	}
	out.push_str("\n|---|");
	for _ in from..=year {
		out.push_str("---:|");
	}
	out.push('\n');
	for row in &rows {
		let name = row.name.as_deref().unwrap_or(&row.code);
		out.push_str(&format!("| {name} (`{}`) |", row.code));
		for (_, value) in &row.years {
			out.push_str(&format!(
				" {} |",
				value.map(|value| scaled(value, name)).unwrap_or_default()
			));
		}
		out.push('\n');
	}
	// The newest year any of these has a value for: an indicator that stopped before it is
	// named with its last year, and so is a window that runs past every value.
	let newest_of = |row: &Read| {
		row.years
			.iter()
			.rev()
			.find_map(|(year, value)| value.is_some().then_some(*year))
	};
	let latest = rows.iter().filter_map(newest_of).max();
	for row in &rows {
		if newest_of(row).is_some_and(|newest| Some(newest) != latest) {
			out.push_str(&format!(
				"{}: nothing in this window after {}\n",
				row.name.as_deref().unwrap_or(&row.code),
				newest_of(row).unwrap_or_default()
			));
		}
	}
	if latest.is_some_and(|latest| latest != year) {
		out.push_str(&format!(
			"the newest year any of these has a value for is {}\n",
			latest.unwrap_or_default()
		));
	}
	// The date most were last updated on, and the rest.
	let mut dates: Vec<(String, usize)> = Vec::new();
	for row in rows.iter().filter(|row| !row.updated.is_empty()) {
		match dates.iter_mut().find(|(date, _)| *date == row.updated) {
			Some(found) => found.1 += 1,
			None => dates.push((row.updated.clone(), 1)),
		}
	}
	if !dates.is_empty() {
		dates.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
		out.push_str(&format!("World Bank's last update: {}", dates[0].0));
		if dates.len() > 1 {
			let others: usize = dates[1..].iter().map(|(_, count)| count).sum();
			out.push_str(&format!(
				" ({} of {} indicators) · also {}",
				dates[0].1,
				dates[0].1 + others,
				dates[1..]
					.iter()
					.map(|(date, count)| format!("{date} ({count})"))
					.collect::<Vec<_>>()
					.join(", ")
			));
		}
		out.push('\n');
	}
	for code in &unknown {
		out.push_str(&format!("the World Bank knows no indicator `{code}`\n"));
	}
	for line in &failed {
		out.push_str(&format!("could not be read: {line}\n"));
	}
	out.push_str("a value is the World Bank's as of each indicator's last update; annual values only. Aggregates (a region or an income group) answer under their own codes, such as EUU or WLD; every indicator's code is at https://data.worldbank.org/indicator\n");
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::http::standin;

	const COUNTRIES: &str = r#"[
{"page":1,"pages":1,"per_page":"400","total":9},
[
{"id":"UKR","iso2Code":"UA","name":"Ukraine","region":{"id":"ECS","iso2code":"Z7","value":"Europe & Central Asia"},"incomeLevel":{"id":"UMC","iso2code":"XT","value":"Upper middle income"},"capitalCity":"Kyiv"},
{"id":"VNM","iso2Code":"VN","name":"Viet Nam","region":{"id":"EAS","iso2code":"4F","value":"East Asia & Pacific"},"incomeLevel":{"id":"LMC","iso2code":"XN","value":"Lower middle income"},"capitalCity":"Hanoi"},
{"id":"KOR","iso2Code":"KR","name":"Korea, Rep.","region":{"id":"EAS","iso2code":"4F","value":"East Asia & Pacific"},"incomeLevel":{"id":"HIC","iso2code":"XD","value":"High income"},"capitalCity":"Seoul"},
{"id":"PRK","iso2Code":"KP","name":"Korea, Dem. People's Rep.","region":{"id":"EAS","iso2code":"4F","value":"East Asia & Pacific"},"incomeLevel":{"id":"LIC","iso2code":"XM","value":"Low income"},"capitalCity":"Pyongyang"},
{"id":"USA","iso2Code":"US","name":"United States","region":{"id":"NAC","iso2code":"XU","value":"North America"},"incomeLevel":{"id":"HIC","iso2code":"XD","value":"High income"},"capitalCity":"Washington D.C."},
{"id":"GBR","iso2Code":"GB","name":"United Kingdom","region":{"id":"ECS","iso2code":"Z7","value":"Europe & Central Asia"},"incomeLevel":{"id":"HIC","iso2code":"XD","value":"High income"},"capitalCity":"London"},
{"id":"RUS","iso2Code":"RU","name":"Russian Federation","region":{"id":"ECS","iso2code":"Z7","value":"Europe & Central Asia"},"incomeLevel":{"id":"UMC","iso2code":"XT","value":"Upper middle income"},"capitalCity":"Moscow"},
{"id":"CIV","iso2Code":"CI","name":"Côte d'Ivoire","region":{"id":"SSF","iso2code":"ZG","value":"Sub-Saharan Africa"},"incomeLevel":{"id":"LMC","iso2code":"XN","value":"Lower middle income"},"capitalCity":"Yamoussoukro"},
{"id":"EUU","iso2Code":"","name":"Euro area","region":{"id":"","iso2code":"","value":""},"incomeLevel":{"id":"","iso2code":"","value":""},"capitalCity":""}
]]"#;

	const POPULATION: &str = r#"[{"page":1,"pages":1,"per_page":"100","total":"6","lastupdated":"2026-07-01"},
[{"indicator":{"id":"SP.POP.TOTL","value":"Population, total"},"country":{"id":"VN","value":"Viet Nam"},"countryiso3code":"VNM","date":"2025","value":101300000.0,"unit":"","obs_status":"","decimal":0},
{"indicator":{"id":"SP.POP.TOTL","value":"Population, total"},"country":{"id":"VN","value":"Viet Nam"},"countryiso3code":"VNM","date":"2024","value":100984447.0,"unit":"","obs_status":"","decimal":0},
{"indicator":{"id":"SP.POP.TOTL","value":"Population, total"},"country":{"id":"VN","value":"Viet Nam"},"countryiso3code":"VNM","date":"2020","value":97462000.0,"unit":"","obs_status":"","decimal":1}]]"#;

	const GDP: &str = r#"[{"page":1,"pages":1,"per_page":"100","total":"6","lastupdated":"2026-11-11"},
[{"indicator":{"id":"NY.GDP.MKTP.KD.ZG","value":"GDP growth (annual %)"},"country":{"id":"VN","value":"Viet Nam"},"countryiso3code":"VNM","date":"2025","value":6.2,"unit":"","obs_status":"","decimal":1},
{"indicator":{"id":"NY.GDP.MKTP.KD.ZG","value":"GDP growth (annual %)"},"country":{"id":"VN","value":"Viet Nam"},"countryiso3code":"VNM","date":"2024","value":null,"unit":"","obs_status":"","decimal":0}]]"#;

	#[test]
	fn a_country_is_found_by_code_by_name_and_by_a_name_the_source_does_not_use() {
		let list = parse_list(COUNTRIES.as_bytes()).expect("a list");
		let id = |wanted: &str| resolve(&list, wanted).map(|country| country.id).ok();
		assert_eq!(id("VNM"), Some("VNM".into()));
		assert_eq!(id("  vn "), Some("VNM".into()));
		assert_eq!(id("vietnam"), Some("VNM".into()));
		assert_eq!(id("Viet Nam"), Some("VNM".into()));
		assert_eq!(id("korea, rep."), Some("KOR".into()));
		assert_eq!(id("south korea"), Some("KOR".into()));
		assert_eq!(id("north korea"), Some("PRK".into()));
		assert_eq!(id("america"), Some("USA".into()));
		assert_eq!(id("russia"), Some("RUS".into()));
		assert_eq!(id("euro area"), Some("EUU".into()));
		assert_eq!(id("cote d'ivoire"), Some("CIV".into()));
		// One country holds every word asked, and no alias says which.
		assert_eq!(id("kingdom"), Some("GBR".into()));
		assert_eq!(id("russian"), Some("RUS".into()));
		// Two hold a word asked: refused, with both named.
		let said = resolve(&list, "united").expect_err("two");
		assert!(
			said.to_string().contains("United Kingdom (GBR)")
				&& said.to_string().contains("United States (USA)"),
			"{said}"
		);
		assert!(
			said.to_string()
				.contains("lists no one country by \"united\""),
			"{said}"
		);
		// Nothing holds it: the nearest names are offered.
		let said = resolve(&list, "tat").expect_err("none");
		assert!(
			said.to_string()
				.contains("the World Bank lists no country by \"tat\""),
			"{said}"
		);
		assert!(resolve(&list, "").is_err());
	}

	#[test]
	fn names_fold_to_one_spelling() {
		assert_eq!(fold("Korea, Rep."), "korea rep");
		assert_eq!(fold("Côte d'Ivoire"), "cote divoire");
		assert_eq!(fold("Timor-Leste"), "timor leste");
		assert_eq!(fold("Türkiye, Dem. Rep."), "turkiye dem rep");
		assert_eq!(fold("  São   Tomé  and Principe "), "sao tome and principe");
		assert_eq!(fold("Bahamas, The"), "bahamas the");
	}

	#[tokio::test]
	async fn a_profile_asks_each_indicator_and_shows_what_came() {
		let (base, seen) = standin::serve(vec![
			standin::route("/country", 200, "application/json", COUNTRIES),
			standin::route(
				"/country/VNM/indicator/SP.POP.TOTL",
				200,
				"application/json",
				POPULATION,
			),
			standin::route(
				"/country/VNM/indicator/NY.GDP.MKTP.KD.ZG",
				200,
				"application/json",
				GDP,
			),
			standin::route(
				"/country/VNM/indicator/XX.NOPE.XX",
				200,
				"application/json",
				r#"[{"message":[{"id":"120","key":"Invalid value","value":"The provided parameter value is not valid"}]}]"#,
			),
			standin::route(
				"/country/VNM/indicator/FP.CPI.TOTL.ZG",
				500,
				"text/plain",
				"later",
			),
		]);
		let endpoints = Endpoints { api: base.clone() };
		let args = CountryProfileArgs {
			country: "Vietnam".to_string(),
			indicators: Some(vec![
				"SP.POP.TOTL".to_string(),
				"ny.gdp.mktp.kd.zg".to_string(),
				"XX.NOPE.XX".to_string(),
				"FP.CPI.TOTL.ZG".to_string(),
				"SP.POP.TOTL ".to_string(),
			]),
			year: Some(2025),
		};
		let out = country_profile_in(&args, &endpoints)
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.starts_with(
				"country_profile: Viet Nam · VNM · East Asia & Pacific · Lower middle income · asked "
			),
			"{out}"
		);
		assert!(
			out.contains("| indicator | 2020 | 2021 | 2022 | 2023 | 2024 | 2025 |\n"),
			"{out}"
		);
		assert!(
			out.contains(
				"| Population, total (`SP.POP.TOTL`) | 97.5 M |  |  |  | 101.0 M | 101.3 M |\n"
			),
			"{out}"
		);
		assert!(
			out.contains(
				"| GDP growth (annual %) (`NY.GDP.MKTP.KD.ZG`) |  |  |  |  |  | 6.2 |\n"
			),
			"{out}"
		);
		assert!(
			out.contains("the World Bank knows no indicator `XX.NOPE.XX`\n"),
			"{out}"
		);
		assert!(out.contains("could not be read: FP.CPI.TOTL.ZG: "), "{out}");
		let seen = seen.lock().unwrap();
		assert!(
			seen.iter().any(|line| line.contains(
				"/country/VNM/indicator/SP.POP.TOTL?format=json&date=2020%3A2025&per_page=100"
			)),
			"{seen:?}"
		);
		// Asked once, though named twice.
		assert_eq!(
			seen.iter()
				.filter(|line| line.contains("/indicator/SP.POP.TOTL?"))
				.count(),
			1,
			"{seen:?}"
		);
	}

	#[tokio::test]
	async fn what_the_source_does_not_know_says_what_to_do() {
		let (base, _seen) = standin::serve(vec![
			standin::route("/country", 200, "application/json", COUNTRIES),
			standin::route(
				"/country/VNM/indicator/XX.NOPE.XX",
				200,
				"application/json",
				r#"[{"message":[{"id":"120","key":"Invalid value","value":"no"}]}]"#,
			),
			standin::route(
				"/country/VNM/indicator/FP.CPI.TOTL.ZG",
				503,
				"text/plain",
				"later",
			),
		]);
		let endpoints = Endpoints { api: base.clone() };
		let profile =
			|country: &str, indicators: Vec<String>, year: Option<u16>| CountryProfileArgs {
				country: country.to_string(),
				indicators: Some(indicators),
				year,
			};
		let said = country_profile_in(
			&profile("Atlantis", vec!["SP.POP.TOTL".into()], None),
			&endpoints,
		)
		.await
		.expect_err("no such country");
		assert!(
			said.to_string()
				.contains("the World Bank lists no country by \"Atlantis\""),
			"{said}"
		);
		let said = country_profile_in(
			&profile("VNM", vec!["XX.NOPE.XX".into()], Some(2025)),
			&endpoints,
		)
		.await
		.expect_err("no such indicator");
		assert!(
			said.to_string()
				.contains("the World Bank knows no indicator named `XX.NOPE.XX`"),
			"{said}"
		);
		let said = country_profile_in(
			&profile("VNM", vec!["FP.CPI.TOTL.ZG".into()], Some(2025)),
			&endpoints,
		)
		.await
		.expect_err("a source down");
		assert!(
			said.to_string()
				.contains("it answered nothing for Viet Nam (VNM): FP.CPI.TOTL.ZG"),
			"{said}"
		);
		let said = country_profile_in(
			&profile("VNM", vec!["SP.POP.TOTL".into()], Some(1800)),
			&endpoints,
		)
		.await
		.expect_err("a year before the source began");
		assert!(
			said.to_string().starts_with("year must be 1960..="),
			"{said}"
		);
		let said = country_profile_in(
			&profile(
				"VNM",
				(0..MAX_INDICATORS + 1)
					.map(|at| format!("X{at}.Y"))
					.collect(),
				None,
			),
			&endpoints,
		)
		.await
		.expect_err("too many");
		assert!(
			said.to_string()
				.contains(&format!("ask for at most {MAX_INDICATORS} indicators")),
			"{said}"
		);
	}

	#[test]
	fn values_are_scaled_by_their_size_and_their_unit() {
		assert_eq!(scaled(214_233_312_784.4, "GDP (current US$)"), "214.2 B");
		assert_eq!(
			scaled(690_445_995_589.3, "GDP, PPP (current international $)"),
			"690.4 B"
		);
		assert_eq!(scaled(101_300_000.0, "Population, total"), "101.3 M");
		assert_eq!(scaled(5_865.88, "GDP per capita (current US$)"), "5,865.9");
		assert_eq!(scaled(39.561, "Military expenditure (% of GDP)"), "39.6");
		assert_eq!(scaled(-28.76, "GDP growth (annual %)"), "-28.8");
		assert_eq!(scaled(1.5e13, "GDP (current US$)"), "15.00 T");
		assert_eq!(grouped(-1234567.25, 2), "-1,234,567.25");
		assert_eq!(grouped(999.0, 0), "999");
	}

	#[test]
	fn indicators_are_codes_each_once() {
		let asked = indicators(&Some(vec![
			" sp.pop.totl ".to_string(),
			"SP.POP.TOTL".to_string(),
			"MS.MIL.XPND.GD.ZS".to_string(),
		]))
		.expect("codes");
		assert_eq!(asked, ["SP.POP.TOTL", "MS.MIL.XPND.GD.ZS"]);
		let said = indicators(&Some(vec!["bad code".to_string()])).expect_err("not a code");
		assert!(
			said.to_string().contains(
				"an indicator is a World Bank code, such as NY.GDP.MKTP.CD, not \"BAD CODE\""
			),
			"{said}"
		);
		assert_eq!(indicators(&None).expect("default"), DEFAULT);
		assert_eq!(indicators(&Some(Vec::new())).expect("default"), DEFAULT);
	}

	#[ignore = "makes real network requests"]
	#[tokio::test]
	async fn live_country_profile() {
		let args = CountryProfileArgs {
			country: "Vietnam".to_string(),
			indicators: None,
			year: None,
		};
		let out = country_profile_in(&args, &Endpoints::live())
			.await
			.expect("the real source answers");
		println!("{out}");
		let args = CountryProfileArgs {
			country: "USA".to_string(),
			indicators: Some(vec!["MS.MIL.XPND.CD".to_string()]),
			year: Some(2024),
		};
		let out = country_profile_in(&args, &Endpoints::live())
			.await
			.expect("the real source answers");
		println!("{out}");
	}
}
