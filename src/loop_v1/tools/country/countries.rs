//! The countries: every one the World Bank lists, read once a day, and the one asked for, found
//! by its code, its name, a name the World Bank does not use, or as the only one whose name
//! holds every word asked.

use std::{sync::Arc, time::Duration};

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::Value;
use url::Url;

use super::Endpoints;
use crate::loop_v1::tools::{http, osint_lookup::under};

/// How long the list of countries is held for, in this process.
const FRESH: Duration = Duration::from_secs(86_400);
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
/// A country as the World Bank lists it. A region or an income group is listed the same way,
/// with nothing for its own region.
#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct Country {
	pub(super) id: String,
	#[serde(default, rename = "iso2Code")]
	iso2: String,
	#[serde(default)]
	pub(super) name: String,
	#[serde(default)]
	pub(super) region: Part,
	#[serde(default, rename = "incomeLevel")]
	pub(super) income: Part,
}

/// What a country is part of, by its name.
#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct Part {
	#[serde(default)]
	pub(super) value: String,
}

type List = Vec<Country>;

/// The address of one ask.
pub(super) fn ask(
	base: &str,
	path: &str,
	pairs: &[(&str, &str)],
) -> Result<Url, ToolExecutionError> {
	let mut url = under(base, path)?;
	url.query_pairs_mut().extend_pairs(pairs.iter().copied());
	Ok(url)
}

/// Every country the World Bank lists, read once a day.
pub(super) async fn list(endpoints: &Endpoints) -> Result<Arc<List>, ToolExecutionError> {
	let url = ask(
		&endpoints.api,
		"/country",
		&[("format", "json"), ("per_page", "400")],
	)?;
	let body = http::daily(&url, "application/json", http::CAP, FRESH).await?;
	parse_list(&body)
}

pub(super) fn parse_list(body: &[u8]) -> Result<Arc<List>, ToolExecutionError> {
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
pub(super) fn fold(name: &str) -> String {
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
pub(super) fn resolve(list: &List, wanted: &str) -> Result<Country, ToolExecutionError> {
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
